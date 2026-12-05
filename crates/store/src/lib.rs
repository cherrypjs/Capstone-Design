//! TDFix 저장소.
//!
//! 원본은 공유폴더의 케이스별 JSON 파일, 검색은 PC마다 가진 로컬 SQLite 인덱스.
//! `Store` 하나로 등록·수정·삭제·검색·동기화·가져오기를 묶어 GUI·CLI 가 같은 코드를 씀.

pub mod error;
pub mod feedback;
pub mod import;
pub mod index;
pub mod search;
pub mod settings;
pub mod share;
pub mod sync;

use std::path::Path;
use std::time::SystemTime;

use chrono::{DateTime, FixedOffset, Local, SecondsFormat};
use rusqlite::TransactionBehavior;
use serde::{Deserialize, Serialize};
use tdfix_core::{Case, CaseDraft, Config};
use ulid::Ulid;

pub use error::{Result, StoreError};
pub use import::{ImportOptions, ImportReport};
pub use index::{Index, RecentValues};
pub use search::{SearchHit, SearchQuery, SearchResponse};
pub use settings::Settings;
pub use share::Share;
pub use sync::{SyncMode, SyncReport};

use feedback::FeedbackRecord;

/// 지금 시각 RFC3339 (로컬 시간대, 초 단위)
pub fn now_string() -> String {
    Local::now().to_rfc3339_opts(SecondsFormat::Secs, true)
}

pub fn now_fixed() -> DateTime<FixedOffset> {
    Local::now().fixed_offset()
}

/// 상세 화면용
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CaseDetail {
    pub case: Case,
    pub helpful: u32,
    /// 공유폴더에 접근 못 해 인덱스 사본을 보여주는 중
    pub from_cache: bool,
    /// 검색 로그와 겹치는 원문 줄 번호 (0부터)
    pub highlight_lines: Vec<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct IndexStatus {
    pub cases: i64,
    pub deleted: i64,
    pub last_sync: Option<String>,
    pub last_full_sync: Option<String>,
    /// patterns.toml 오류 (있으면 화면에 표시, 이전 설정으로 계속 동작)
    pub config_error: Option<String>,
    pub index_path: String,
    pub share_root: String,
}

pub struct Store {
    pub share: Share,
    pub index: Index,
    pub user: String,
    /// 열 때 공유폴더에 접근하지 못했으면 그 이유 (로컬 인덱스로 검색만 가능)
    pub offline: Option<String>,
}

impl Store {
    /// 공유폴더·인덱스 열기. 공유폴더에 폴더 구조와 기본 설정이 없으면 만듦.
    /// 공유폴더에 접근 못 해도 로컬 인덱스로 검색은 되게 열어 둠 (저장은 오류).
    pub fn open(share_root: &Path, index_path: &Path, user: &str) -> Result<Store> {
        let share = Share::new(share_root);
        let offline = share.init().err().map(|e| e.to_string());
        let (given, cfg_err) = if offline.is_none() {
            match share.read_config() {
                Ok(Some((text, _))) => match Config::from_toml(&text) {
                    Ok(c) => (Some((c, text)), None),
                    // 설정이 깨졌으면 마지막으로 정상이던 설정(인덱스에 저장된 것)으로 동작
                    Err(e) => (None, Some(e.to_string())),
                },
                Ok(None) => (None, None),
                Err(e) => (None, Some(e.to_string())),
            }
        } else {
            (None, None)
        };
        let root_str = share_root.display().to_string();
        let index = Index::open(index_path, &root_str, given)?;
        if offline.is_none() {
            index.set_meta("config_error", cfg_err.as_deref().unwrap_or(""))?;
        }
        Ok(Store { share, index, user: user.trim().to_string(), offline })
    }

    pub fn status(&self) -> Result<IndexStatus> {
        let (cases, deleted) = self.index.counts()?;
        let nonempty = |v: Option<String>| v.filter(|s| !s.is_empty());
        Ok(IndexStatus {
            cases,
            deleted,
            last_sync: nonempty(self.index.meta("last_sync")?),
            last_full_sync: nonempty(self.index.meta("last_full_sync")?),
            config_error: nonempty(self.index.meta("config_error")?),
            index_path: self.index.path().display().to_string(),
            share_root: self.share.root().display().to_string(),
        })
    }

    pub fn sync(&mut self, mode: SyncMode) -> Result<SyncReport> {
        sync::sync(&self.share, &mut self.index, mode)
    }

    /// 로컬 인덱스를 비우고 공유폴더에서 전부 다시 읽음
    pub fn rebuild(&mut self) -> Result<SyncReport> {
        self.index.clear_all()?;
        self.sync(SyncMode::Full)
    }

    pub fn search(&mut self, q: &SearchQuery) -> Result<SearchResponse> {
        self.index.refresh_config()?;
        search::search(&self.index, q, now_fixed())
    }

    /// 케이스 1건. 공유폴더에서 최신본을 읽고, 안 되면 인덱스 사본.
    pub fn get(&mut self, id: &str, query_text: Option<&str>) -> Result<CaseDetail> {
        self.index.refresh_config()?;
        let rel = self.index.rel_path_of(id)?.ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        let (case, from_cache) = match self.share.read_case(&rel) {
            Ok((c, stamp)) => {
                // 읽은 김에 인덱스도 최신으로
                if self.index.cached_case(id)?.as_ref() != Some(&c) {
                    let cfg = self.index.cfg.clone();
                    let tx = self.index.conn_mut().transaction_with_behavior(TransactionBehavior::Immediate)?;
                    index::upsert_case(&tx, &cfg, &c, &rel)?;
                    index::set_file(&tx, &rel, "case", stamp)?;
                    tx.commit()?;
                }
                (c, false)
            }
            Err(StoreError::Io { .. }) => {
                let c = self.index.cached_case(id)?.ok_or_else(|| StoreError::NotFound(id.to_string()))?;
                (c, true)
            }
            Err(e) => return Err(e),
        };
        let highlight_lines = match query_text {
            Some(q) if !q.trim().is_empty() => {
                let targets = tdfix_core::normalize::normalize_lines(&self.index.cfg, q).into_iter().collect();
                tdfix_core::normalize::matching_line_indices(&self.index.cfg, &case.raw_log, &targets)
            }
            _ => Vec::new(),
        };
        let helpful = self.index.helpful_count(id)?;
        Ok(CaseDetail { case, helpful, from_cache, highlight_lines })
    }

    /// 새 케이스 등록
    pub fn create(&mut self, draft: &CaseDraft) -> Result<Case> {
        let d = draft.cleaned();
        d.validate().map_err(StoreError::Validation)?;
        let case = Case::new(Ulid::new().to_string(), now_string(), self.user.clone(), &d);
        self.write_and_index(&case)?;
        Ok(case)
    }

    /// 수정. 저장 직전 원본 rev 확인 → 내가 연 뒤 바뀌었으면 Conflict (최신본 포함)
    pub fn update(&mut self, id: &str, base_rev: u32, draft: &CaseDraft) -> Result<Case> {
        let d = draft.cleaned();
        d.validate().map_err(StoreError::Validation)?;
        let current = self.read_current(id)?;
        if current.rev != base_rev {
            return Err(StoreError::Conflict { base: base_rev, current: Box::new(current) });
        }
        let next = current.apply(&d, now_string(), &self.user);
        self.write_and_index(&next)?;
        Ok(next)
    }

    /// 삭제(표시만)·복구. 파일은 남김.
    pub fn set_deleted(&mut self, id: &str, base_rev: u32, deleted: bool) -> Result<Case> {
        let current = self.read_current(id)?;
        if current.rev != base_rev {
            return Err(StoreError::Conflict { base: base_rev, current: Box::new(current) });
        }
        let mut next = current.apply(&current.draft(), now_string(), &self.user);
        next.deleted = deleted;
        self.write_and_index(&next)?;
        Ok(next)
    }

    /// "도움됨" 표시 → 다음 검색 순위에 반영. 반환: 새 도움됨 수
    pub fn mark_helpful(&mut self, id: &str, codes: &[String]) -> Result<u32> {
        if self.index.rel_path_of(id)?.is_none() {
            return Err(StoreError::NotFound(id.to_string()));
        }
        let rec = FeedbackRecord { case_id: id.to_string(), ts: now_string(), codes: codes.to_vec() };
        let line = serde_json::to_string(&rec).map_err(|e| StoreError::Other(e.to_string()))?;
        let stamp = self.share.append_feedback(&self.user, &line)?;
        let user_key = share::safe_file_name(&self.user);
        let rel = Share::feedback_rel(&self.user);
        let conn = self.index.conn();
        index::add_helpful(conn, id, &user_key, &rec.day())?;
        index::set_file(conn, &rel, "feedback", stamp)?;
        self.index.helpful_count(id)
    }

    /// 상세 화면 하단 "유사 케이스"
    pub fn similar(&mut self, id: &str, n: usize) -> Result<Vec<SearchHit>> {
        let Some(case) = self.index.cached_case(id)? else { return Ok(Vec::new()) };
        let q = SearchQuery {
            text: format!("{}\n{}", case.symptom, case.raw_log),
            equip_model: case.equip_model.clone(),
            codes: case.error_codes.clone(),
            limit: Some(n),
            exclude_id: Some(case.id.clone()),
            ..Default::default()
        };
        let mut r = self.search(&q)?;
        r.hits.retain(|h| h.score.total > 0.0);
        Ok(r.hits)
    }

    pub fn recent_values(&self) -> Result<RecentValues> {
        self.index.recent_values()
    }

    /// 기존 이력 CSV 가져오기. dry_run 이면 결과만.
    pub fn import_csv(&mut self, path: &Path, opts: &ImportOptions) -> Result<ImportReport> {
        let bytes = std::fs::read(path).map_err(|e| StoreError::io(path, e))?;
        self.import_csv_bytes(&bytes, opts)
    }

    pub fn import_csv_bytes(&mut self, bytes: &[u8], opts: &ImportOptions) -> Result<ImportReport> {
        // 중복 판단은 인덱스로 하므로 먼저 공유폴더와 맞춤 (누가 파일을 지우거나 되살렸을 수 있음).
        // 공유폴더에 못 가면 미리 보기는 이 PC 사본 기준으로 계속, 실제 가져오기는 중단.
        if let Err(e) = self.sync(SyncMode::Full) {
            if !opts.dry_run {
                return Err(e);
            }
        }
        self.index.refresh_config()?;
        let (rows, mut report) = import::parse_csv(bytes, opts, &self.index.cfg);
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            if !seen.insert(row.import_key.clone()) || self.index.import_key_exists(&row.import_key)? {
                report.skipped_duplicate += 1;
                continue;
            }
            if opts.dry_run {
                report.imported += 1;
                continue;
            }
            let created = row.created_at.clone().unwrap_or_else(now_string);
            // ULID 시간부를 발생 일시로 맞춰 파일명 순서 = 시간 순서
            let when = DateTime::parse_from_rfc3339(&created)
                .map(SystemTime::from)
                .unwrap_or_else(|_| SystemTime::now());
            let id = Ulid::from_datetime(when).to_string();
            let author = row.author.clone().unwrap_or_else(|| format!("{} (가져오기)", self.user));
            let mut case = Case::new(id, created, author, &row.draft);
            case.import_key = Some(row.import_key.clone());
            match self.write_and_index(&case) {
                Ok(()) => report.imported += 1,
                Err(e) => report.failed.push(import::ImportIssue { row: row.row, message: e.to_string() }),
            }
        }
        Ok(report)
    }

    fn read_current(&self, id: &str) -> Result<Case> {
        let rel = self.index.rel_path_of(id)?.ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        Ok(self.share.read_case(&rel)?.0)
    }

    /// 공유폴더에 저장 → 바로 로컬 인덱스에도 반영 ("저장 직후" 동기화)
    fn write_and_index(&mut self, case: &Case) -> Result<()> {
        let stamp = self.share.write_case(case, &self.user)?;
        let rel = case.rel_path();
        let cfg = self.index.cfg.clone();
        let tx = self.index.conn_mut().transaction_with_behavior(TransactionBehavior::Immediate)?;
        index::upsert_case(&tx, &cfg, case, &rel)?;
        index::set_file(&tx, &rel, "case", stamp)?;
        tx.commit()?;
        Ok(())
    }
}
