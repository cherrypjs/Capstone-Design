//! TDFix 앱 서비스 계층.
//!
//! 화면(Tauri)과 개발용 HTTP 서버가 같은 코드를 쓰도록
//! 모든 기능을 `App::dispatch(명령, JSON 인자) → JSON` 하나로 노출함.
//!
//! - 설정 (공유폴더 경로, 사용자명)
//! - 화면용 Store (검색·등록·수정)
//! - 백그라운드 동기화 스레드 (자기 Store 를 따로 가짐 → 동기화 중에도 검색이 안 막힘)
//!   시작 시 전체, 5분마다 빠른 동기화, 30분마다 전체

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tdfix_core::{Case, CaseDraft, FieldError};
use tdfix_store::{
    settings, ImportOptions, IndexStatus, SearchQuery, Settings, Store, StoreError, SyncMode, SyncReport,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 빠른 동기화 주기
pub const SYNC_INTERVAL: Duration = Duration::from_secs(5 * 60);
/// 몇 번째 빠른 동기화마다 전체 동기화할지 (5분 × 6 = 30분)
pub const FULL_EVERY: u32 = 6;

/// 화면에 돌려주는 오류
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiError {
    /// validation | conflict | not_found | not_configured | io | bad_request | other
    pub kind: String,
    pub message: String,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub errors: Vec<FieldError>,
    /// 충돌 시 공유폴더의 최신본
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub current: Option<Case>,
}

impl ApiError {
    pub fn new(kind: &str, message: impl Into<String>) -> ApiError {
        ApiError { kind: kind.into(), message: message.into(), errors: vec![], current: None }
    }
}

impl From<StoreError> for ApiError {
    fn from(e: StoreError) -> ApiError {
        let message = e.to_string();
        match e {
            StoreError::Validation(errors) => ApiError { kind: "validation".into(), message, errors, current: None },
            StoreError::Conflict { current, .. } => {
                ApiError { kind: "conflict".into(), message, errors: vec![], current: Some(*current) }
            }
            StoreError::NotFound(_) => ApiError::new("not_found", message),
            StoreError::Io { .. } => ApiError::new("io", message),
            _ => ApiError::new("other", message),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

pub type ApiResult = Result<Value, ApiError>;

/// 동기화 상태 (화면이 주기적으로 읽어 감)
#[derive(Debug, Clone, Default, Serialize)]
pub struct SyncState {
    pub running: bool,
    pub last: Option<SyncReport>,
    /// 마지막 동기화 실패 사유 (공유폴더 연결 끊김 등)
    pub last_error: Option<String>,
    /// 동기화가 끝날 때마다 +1 → 화면이 바뀐 걸 알고 검색 결과를 새로 고침
    pub generation: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct AppStatus {
    pub version: String,
    pub configured: bool,
    pub settings: Settings,
    pub local_dir: String,
    /// 열기 실패 사유 (설정은 됐는데 인덱스를 못 연 경우)
    pub open_error: Option<String>,
    /// 공유폴더 연결 안 됨 (로컬 캐시로 검색만 가능)
    pub offline: Option<String>,
    pub index: Option<IndexStatus>,
    pub sync: SyncState,
}

enum WorkerMsg {
    Sync(SyncMode),
    Rebuild,
    Stop,
}

struct Worker {
    tx: Sender<WorkerMsg>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    fn stop(mut self) {
        let _ = self.tx.send(WorkerMsg::Stop);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

pub struct App {
    local_dir: PathBuf,
    settings: Mutex<Settings>,
    store: Mutex<Option<Store>>,
    open_error: Mutex<Option<String>>,
    sync: Arc<Mutex<SyncState>>,
    worker: Mutex<Option<Worker>>,
    /// false 면 백그라운드 동기화 안 돌림 (테스트·CLI)
    background: bool,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // 다른 스레드가 패닉해도 상태는 계속 씀
    m.lock().unwrap_or_else(|p| p.into_inner())
}

impl App {
    /// 기본 로컬 폴더(%LOCALAPPDATA%\TDFix)의 설정으로 시작
    pub fn start() -> Arc<App> {
        App::start_in(settings::local_dir(), true)
    }

    pub fn start_in(local_dir: PathBuf, background: bool) -> Arc<App> {
        let s = Settings::load_from(&local_dir.join("settings.toml"));
        let app = Arc::new(App {
            local_dir,
            settings: Mutex::new(s),
            store: Mutex::new(None),
            open_error: Mutex::new(None),
            sync: Arc::new(Mutex::new(SyncState::default())),
            worker: Mutex::new(None),
            background,
        });
        app.reopen();
        app
    }

    fn index_path(&self) -> PathBuf {
        self.local_dir.join("index.sqlite")
    }

    /// 설정대로 Store 를 다시 열고 동기화 스레드를 새로 띄움
    fn reopen(&self) {
        if let Some(w) = lock(&self.worker).take() {
            w.stop();
        }
        let s = lock(&self.settings).clone();
        *lock(&self.store) = None;
        *lock(&self.open_error) = None;
        *lock(&self.sync) = SyncState::default();
        if !s.is_configured() {
            return;
        }
        match Store::open(Path::new(s.share_root.trim()), &self.index_path(), s.user_name.trim()) {
            Ok(store) => {
                *lock(&self.store) = Some(store);
                if self.background {
                    *lock(&self.worker) = Some(self.spawn_worker(&s));
                }
            }
            Err(e) => *lock(&self.open_error) = Some(e.to_string()),
        }
    }

    fn spawn_worker(&self, s: &Settings) -> Worker {
        let (tx, rx) = mpsc::channel::<WorkerMsg>();
        let share_root = PathBuf::from(s.share_root.trim());
        let user = s.user_name.trim().to_string();
        let index_path = self.index_path();
        let state = self.sync.clone();
        let handle = std::thread::Builder::new()
            .name("tdfix-sync".into())
            .spawn(move || {
                let mut store: Option<Store> = None;
                let mut ticks: u32 = 0;
                // 시작 직후 전체 동기화
                let mut next: Option<WorkerMsg> = Some(WorkerMsg::Sync(SyncMode::Full));
                loop {
                    let msg = match next.take() {
                        Some(m) => m,
                        None => match rx.recv_timeout(SYNC_INTERVAL) {
                            Ok(m) => m,
                            Err(RecvTimeoutError::Timeout) => {
                                ticks += 1;
                                if ticks % FULL_EVERY == 0 {
                                    WorkerMsg::Sync(SyncMode::Full)
                                } else {
                                    WorkerMsg::Sync(SyncMode::Quick)
                                }
                            }
                            Err(RecvTimeoutError::Disconnected) => return,
                        },
                    };
                    let (mode, rebuild) = match msg {
                        WorkerMsg::Stop => return,
                        WorkerMsg::Sync(m) => (m, false),
                        WorkerMsg::Rebuild => (SyncMode::Full, true),
                    };
                    lock(&state).running = true;
                    if store.is_none() {
                        store = Store::open(&share_root, &index_path, &user).ok();
                    }
                    let result = match store.as_mut() {
                        Some(st) if rebuild => st.rebuild(),
                        Some(st) => st.sync(mode),
                        None => Err(StoreError::Other("인덱스를 열 수 없습니다".into())),
                    };
                    let mut g = lock(&state);
                    g.running = false;
                    g.generation += 1;
                    match result {
                        Ok(r) => {
                            g.last = Some(r);
                            g.last_error = None;
                        }
                        Err(e) => {
                            g.last_error = Some(e.to_string());
                            // 공유폴더 오류면 다음 주기에 다시 열어 봄
                            if matches!(e, StoreError::Io { .. }) {
                                store = None;
                            }
                        }
                    }
                }
            })
            .expect("동기화 스레드 시작 실패");
        Worker { tx, handle: Some(handle) }
    }

    fn kick(&self, msg: WorkerMsg) -> bool {
        if let Some(w) = lock(&self.worker).as_ref() {
            w.tx.send(msg).is_ok()
        } else {
            false
        }
    }

    pub fn status(&self) -> AppStatus {
        let settings = lock(&self.settings).clone();
        let store = lock(&self.store);
        let sync = lock(&self.sync).clone();
        let index = store.as_ref().and_then(|s| s.status().ok());
        // 공유폴더 연결 상태: 최근 동기화 결과로 판단 (UNC 경로를 매번 확인하면 끊겼을 때 화면이 멈춤)
        let offline = match (&sync.last_error, store.as_ref()) {
            (Some(e), _) => Some(e.clone()),
            (None, Some(s)) if sync.last.is_none() => s.offline.clone(),
            _ => None,
        };
        AppStatus {
            version: VERSION.into(),
            configured: settings.is_configured(),
            settings,
            local_dir: self.local_dir.display().to_string(),
            open_error: lock(&self.open_error).clone(),
            offline,
            index,
            sync,
        }
    }

    fn with_store<T>(&self, f: impl FnOnce(&mut Store) -> Result<T, StoreError>) -> Result<T, ApiError> {
        let mut g = lock(&self.store);
        match g.as_mut() {
            Some(s) => f(s).map_err(ApiError::from),
            None => {
                let msg = lock(&self.open_error)
                    .clone()
                    .unwrap_or_else(|| "공유폴더 경로와 사용자명을 먼저 설정하세요".into());
                Err(ApiError::new("not_configured", msg))
            }
        }
    }

    /// 화면에서 오는 모든 요청의 입구
    pub fn dispatch(&self, cmd: &str, args: Value) -> ApiResult {
        let args = if args.is_null() { json!({}) } else { args };
        match cmd {
            "status" => to_value(self.status()),
            "save_settings" => {
                let a: SettingsArgs = parse(args)?;
                self.save_settings(a)
            }
            "analyze" => {
                let a: TextArgs = parse(args)?;
                let cfg = self.with_store(|s| {
                    s.index.refresh_config()?;
                    Ok(s.index.cfg.clone())
                });
                let cfg = cfg.unwrap_or_else(|_| tdfix_core::Config::default_config());
                to_value(tdfix_core::analyze(&cfg, &a.text))
            }
            "search" => {
                let q: SearchQuery = parse(args)?;
                to_value(self.with_store(|s| s.search(&q))?)
            }
            "get_case" => {
                let a: GetArgs = parse(args)?;
                to_value(self.with_store(|s| s.get(&a.id, a.query_text.as_deref()))?)
            }
            "similar" => {
                let a: SimilarArgs = parse(args)?;
                to_value(self.with_store(|s| s.similar(&a.id, a.n.unwrap_or(3)))?)
            }
            "create_case" => {
                let a: CreateArgs = parse(args)?;
                let c = self.with_store(|s| s.create(&a.draft))?;
                to_value(c)
            }
            "update_case" => {
                let a: UpdateArgs = parse(args)?;
                to_value(self.with_store(|s| s.update(&a.id, a.base_rev, &a.draft))?)
            }
            "delete_case" | "restore_case" => {
                let a: RevArgs = parse(args)?;
                let deleted = cmd == "delete_case";
                to_value(self.with_store(|s| s.set_deleted(&a.id, a.base_rev, deleted))?)
            }
            "mark_helpful" => {
                let a: HelpfulArgs = parse(args)?;
                let n = self.with_store(|s| s.mark_helpful(&a.id, &a.codes))?;
                Ok(json!({ "helpful": n }))
            }
            "recent_values" => to_value(self.with_store(|s| s.recent_values())?),
            "sync_now" => {
                let a: SyncArgs = parse(args)?;
                let mode = if a.full { SyncMode::Full } else { SyncMode::Quick };
                if !self.kick(WorkerMsg::Sync(mode)) {
                    // 백그라운드 스레드가 없으면 (CLI·테스트) 바로 실행
                    let r = self.with_store(|s| s.sync(mode))?;
                    let mut g = lock(&self.sync);
                    g.last = Some(r);
                    g.generation += 1;
                }
                to_value(self.status())
            }
            "rebuild_index" => {
                if !self.kick(WorkerMsg::Rebuild) {
                    let r = self.with_store(|s| s.rebuild())?;
                    let mut g = lock(&self.sync);
                    g.last = Some(r);
                    g.generation += 1;
                } else {
                    lock(&self.sync).running = true;
                }
                to_value(self.status())
            }
            "import_csv" => {
                let a: ImportArgs = parse(args)?;
                let opts = ImportOptions { default_model: a.default_model, dry_run: a.dry_run };
                let path = PathBuf::from(a.path.trim().trim_matches('"'));
                to_value(self.with_store(|s| s.import_csv(&path, &opts))?)
            }
            _ => Err(ApiError::new("bad_request", format!("알 수 없는 명령: {cmd}"))),
        }
    }

    fn save_settings(&self, a: SettingsArgs) -> ApiResult {
        let share_root = a.share_root.trim().trim_matches('"').trim_end_matches(['\\', '/']).to_string();
        let user_name = a.user_name.trim().to_string();
        let mut errors = Vec::new();
        if share_root.is_empty() {
            errors.push(FieldError { field: "share_root".into(), message: "공유폴더 경로를 입력하세요".into() });
        }
        if user_name.is_empty() {
            errors.push(FieldError { field: "user_name".into(), message: "사용자명을 입력하세요".into() });
        }
        if errors.is_empty() {
            let share = tdfix_store::Share::new(&share_root);
            if !Path::new(&share_root).is_dir() {
                errors.push(FieldError {
                    field: "share_root".into(),
                    message: "폴더가 없거나 접근할 수 없습니다".into(),
                });
            } else if let Err(e) = share.check_writable() {
                errors.push(FieldError { field: "share_root".into(), message: format!("쓰기 권한이 없습니다: {e}") });
            }
        }
        if !errors.is_empty() {
            return Err(ApiError { kind: "validation".into(), message: "설정을 확인하세요".into(), errors, current: None });
        }
        let s = Settings { share_root, user_name };
        s.save_to(&self.local_dir.join("settings.toml")).map_err(ApiError::from)?;
        let changed = *lock(&self.settings) != s;
        *lock(&self.settings) = s;
        if changed || lock(&self.store).is_none() {
            self.reopen();
        }
        to_value(self.status())
    }

    /// 앱 종료 시 동기화 스레드 정리
    pub fn shutdown(&self) {
        if let Some(w) = lock(&self.worker).take() {
            w.stop();
        }
    }
}

fn to_value<T: Serialize>(v: T) -> ApiResult {
    serde_json::to_value(v).map_err(|e| ApiError::new("other", e.to_string()))
}

fn parse<T: for<'de> Deserialize<'de>>(v: Value) -> Result<T, ApiError> {
    serde_json::from_value(v).map_err(|e| ApiError::new("bad_request", format!("잘못된 요청: {e}")))
}

#[derive(Deserialize)]
struct SettingsArgs {
    #[serde(default)]
    share_root: String,
    #[serde(default)]
    user_name: String,
}

#[derive(Deserialize)]
struct TextArgs {
    #[serde(default)]
    text: String,
}

#[derive(Deserialize)]
struct GetArgs {
    id: String,
    #[serde(default)]
    query_text: Option<String>,
}

#[derive(Deserialize)]
struct SimilarArgs {
    id: String,
    #[serde(default)]
    n: Option<usize>,
}

#[derive(Deserialize)]
struct CreateArgs {
    draft: CaseDraft,
}

#[derive(Deserialize)]
struct UpdateArgs {
    id: String,
    base_rev: u32,
    draft: CaseDraft,
}

#[derive(Deserialize)]
struct RevArgs {
    id: String,
    base_rev: u32,
}

#[derive(Deserialize)]
struct HelpfulArgs {
    id: String,
    #[serde(default)]
    codes: Vec<String>,
}

#[derive(Deserialize)]
struct SyncArgs {
    #[serde(default)]
    full: bool,
}

#[derive(Deserialize)]
struct ImportArgs {
    path: String,
    #[serde(default)]
    default_model: String,
    #[serde(default)]
    dry_run: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_run_then_configure_then_use() {
        let local = tempfile::tempdir().unwrap();
        let share = tempfile::tempdir().unwrap();
        let app = App::start_in(local.path().to_path_buf(), false);
        let st = app.status();
        assert!(!st.configured);
        let err = app.dispatch("search", json!({"text": "E1023"})).unwrap_err();
        assert_eq!(err.kind, "not_configured");

        // 잘못된 경로
        let err = app
            .dispatch("save_settings", json!({"share_root": "/no/such/dir", "user_name": "박준서"}))
            .unwrap_err();
        assert_eq!(err.kind, "validation");
        assert_eq!(err.errors[0].field, "share_root");

        let st = app
            .dispatch("save_settings", json!({"share_root": share.path(), "user_name": "박준서"}))
            .unwrap();
        assert_eq!(st["configured"], json!(true));
        assert!(local.path().join("settings.toml").exists());

        let c = app
            .dispatch(
                "create_case",
                json!({"draft": {"equip_model": "WB-A100", "raw_log": "[ERR] E1023 Bond force over limit: 150g", "action": "Capillary 교체"}}),
            )
            .unwrap();
        assert_eq!(c["author"], json!("박준서"));
        assert_eq!(c["error_codes"], json!([]));
        let id = c["id"].as_str().unwrap().to_string();

        let r = app.dispatch("search", json!({"text": "E1023 Bond force over limit: 152.3g"})).unwrap();
        assert_eq!(r["hits"][0]["id"], json!(id));

        // 충돌 → 최신본 포함
        app.dispatch(
            "update_case",
            json!({"id": id, "base_rev": 1, "draft": {"equip_model": "WB-A100", "symptom": "x", "action": "y"}}),
        )
        .unwrap();
        let err = app
            .dispatch(
                "update_case",
                json!({"id": id, "base_rev": 1, "draft": {"equip_model": "WB-A100", "symptom": "z", "action": "w"}}),
            )
            .unwrap_err();
        assert_eq!(err.kind, "conflict");
        assert_eq!(err.current.unwrap().rev, 2);

        let a = app.dispatch("analyze", json!({"text": "ALM-102 vacuum low 3.2kPa"})).unwrap();
        assert_eq!(a["codes"], json!(["ALM102"]));

        let h = app.dispatch("mark_helpful", json!({"id": id})).unwrap();
        assert_eq!(h["helpful"], json!(1));

        let st = app.dispatch("sync_now", json!({"full": true})).unwrap();
        assert_eq!(st["index"]["cases"], json!(1));
        assert!(app.dispatch("nope", Value::Null).is_err());
    }

    #[test]
    fn background_worker_syncs_on_start() {
        let local = tempfile::tempdir().unwrap();
        let share = tempfile::tempdir().unwrap();
        Settings { share_root: share.path().display().to_string(), user_name: "a".into() }
            .save_to(&local.path().join("settings.toml"))
            .unwrap();
        let app = App::start_in(local.path().to_path_buf(), true);
        for _ in 0..100 {
            if app.status().sync.generation > 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let st = app.status();
        assert!(st.sync.last.is_some(), "{:?}", st.sync);
        assert_eq!(st.sync.last.unwrap().mode, "full");
        app.shutdown();
    }
}
