//! 공유폴더 (원본 저장소).
//!
//! ```text
//! \\NAS\TDFix\
//! ├─ cases\2026\12\01JE6R….json   케이스 1건 = 파일 1개 (UTF-8)
//! ├─ feedback\<사용자>.jsonl       "도움됨" 기록, 사용자별 파일에 추가만
//! ├─ config\patterns.toml          팀 공통 에러코드·마스킹 규칙
//! └─ app\TDFix.exe                 배포본
//! ```
//!
//! 잠금 없이 여러 명이 동시에 쓰기 위한 규칙:
//! - 케이스마다 파일 1개, 파일명은 ULID 라 겹치지 않음
//! - 저장은 `.tmp` 로 다 쓴 뒤 이름 변경 → 반쯤 쓴 파일이 남에게 안 보임
//! - 도움됨은 사용자별 파일에 추가만 → 서로 같은 파일을 안 씀

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tdfix_core::{Case, DEFAULT_PATTERNS_TOML};

use crate::error::{Result, StoreError};

pub const CASES_DIR: &str = "cases";
pub const FEEDBACK_DIR: &str = "feedback";
pub const CONFIG_DIR: &str = "config";
pub const APP_DIR: &str = "app";
pub const PATTERNS_FILE: &str = "config/patterns.toml";

/// 파일 변경 감지용 (수정시각 ms, 크기)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    pub mtime: i64,
    pub size: i64,
}

impl FileStamp {
    pub fn of(meta: &fs::Metadata) -> FileStamp {
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        FileStamp { mtime, size: meta.len() as i64 }
    }
}

#[derive(Debug, Clone)]
pub struct Share {
    root: PathBuf,
}

impl Share {
    pub fn new(root: impl Into<PathBuf>) -> Share {
        Share { root: root.into() }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 상대경로("cases/2026/12/x.json") → 실제 경로. 윈도우에서도 / 구분자를 그대로 씀.
    pub fn abs(&self, rel: &str) -> PathBuf {
        let mut p = self.root.clone();
        for part in rel.split('/').filter(|s| !s.is_empty()) {
            p.push(part);
        }
        p
    }

    /// 폴더 구조 만들기. 설정 파일이 없으면 기본값으로 만들어 둠.
    pub fn init(&self) -> Result<()> {
        if !self.root.is_dir() {
            return Err(StoreError::io(
                &self.root,
                std::io::Error::new(std::io::ErrorKind::NotFound, "공유폴더가 없거나 접근할 수 없습니다"),
            ));
        }
        for d in [CASES_DIR, FEEDBACK_DIR, CONFIG_DIR] {
            let p = self.abs(d);
            fs::create_dir_all(&p).map_err(|e| StoreError::io(&p, e))?;
        }
        let cfg = self.abs(PATTERNS_FILE);
        if !cfg.exists() {
            // 두 PC가 동시에 처음 열면 둘 다 쓰려고 할 수 있음 → 결과적으로 파일만 있으면 됨
            if let Err(e) = write_atomic(&cfg, DEFAULT_PATTERNS_TOML.as_bytes(), "init") {
                if !cfg.exists() {
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// 쓰기 권한 확인 (설정 화면에서 경로 저장 전에 씀)
    pub fn check_writable(&self) -> Result<()> {
        let probe = self.root.join(format!(".tdfix-write-test-{}.tmp", std::process::id()));
        fs::write(&probe, b"ok").map_err(|e| StoreError::io(&probe, e))?;
        let _ = fs::remove_file(&probe);
        Ok(())
    }

    pub fn read_case(&self, rel: &str) -> Result<(Case, FileStamp)> {
        let path = self.abs(rel);
        let bytes = fs::read(&path).map_err(|e| StoreError::io(&path, e))?;
        let meta = fs::metadata(&path).map_err(|e| StoreError::io(&path, e))?;
        let text = String::from_utf8_lossy(&bytes);
        let mut case = Case::from_json(&text).map_err(|e| StoreError::BadFile {
            path: rel.to_string(),
            message: e.to_string(),
        })?;
        // 파일명이 곧 id. JSON 안의 id 가 비었거나 다르면 파일명을 따름.
        if let Some(stem) = Path::new(rel).file_stem().and_then(|s| s.to_str()) {
            if case.id != stem {
                case.id = stem.to_string();
            }
        }
        Ok((case, FileStamp::of(&meta)))
    }

    /// 공유폴더 루트가 살아 있는지. 없으면 쓰기 전에 막음
    /// (그냥 쓰면 create_dir_all 이 엉뚱한 곳에 빈 폴더 구조를 새로 만들어 버림).
    fn ensure_root(&self) -> Result<()> {
        if self.root.is_dir() {
            Ok(())
        } else {
            Err(StoreError::io(
                &self.root,
                std::io::Error::new(std::io::ErrorKind::NotFound, "공유폴더에 접근할 수 없습니다"),
            ))
        }
    }

    /// 케이스 저장 (.tmp 로 쓴 뒤 이름 변경). 저장된 파일의 스탬프를 돌려줌.
    pub fn write_case(&self, case: &Case, writer_tag: &str) -> Result<FileStamp> {
        self.ensure_root()?;
        let rel = case.rel_path();
        let path = self.abs(&rel);
        write_atomic(&path, case.to_json_pretty().as_bytes(), writer_tag)?;
        let meta = fs::metadata(&path).map_err(|e| StoreError::io(&path, e))?;
        Ok(FileStamp::of(&meta))
    }

    pub fn read_config(&self) -> Result<Option<(String, FileStamp)>> {
        let path = self.abs(PATTERNS_FILE);
        match fs::read(&path) {
            Ok(bytes) => {
                let meta = fs::metadata(&path).map_err(|e| StoreError::io(&path, e))?;
                let text = String::from_utf8_lossy(&bytes);
                let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
                Ok(Some((text, FileStamp::of(&meta))))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(StoreError::io(&path, e)),
        }
    }

    pub fn feedback_rel(user: &str) -> String {
        format!("{}/{}.jsonl", FEEDBACK_DIR, safe_file_name(user))
    }

    /// 도움됨 기록 1줄 추가
    pub fn append_feedback(&self, user: &str, line: &str) -> Result<FileStamp> {
        self.ensure_root()?;
        let path = self.abs(&Share::feedback_rel(user));
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| StoreError::io(dir, e))?;
        }
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| StoreError::io(&path, e))?;
        let mut buf = line.trim_end().to_string();
        buf.push('\n');
        f.write_all(buf.as_bytes()).map_err(|e| StoreError::io(&path, e))?;
        f.sync_all().map_err(|e| StoreError::io(&path, e))?;
        drop(f);
        let meta = fs::metadata(&path).map_err(|e| StoreError::io(&path, e))?;
        Ok(FileStamp::of(&meta))
    }
}

/// 사용자명 → 파일명에 쓸 수 있는 글자만 (한글·영숫자·-_)
pub fn safe_file_name(s: &str) -> String {
    let t: String = s
        .trim()
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let t = t.trim_matches('_').to_string();
    if t.is_empty() {
        "unknown".into()
    } else {
        t
    }
}

/// 원자적 저장: 같은 폴더에 .tmp 로 끝까지 쓰고 디스크에 내린 뒤 이름 변경.
/// 윈도우에서는 다른 PC가 그 순간 파일을 읽고 있으면 이름 변경이 실패할 수 있어 몇 번 재시도.
pub fn write_atomic(path: &Path, bytes: &[u8], writer_tag: &str) -> Result<()> {
    let dir = path.parent().ok_or_else(|| StoreError::Other(format!("잘못된 경로: {}", path.display())))?;
    fs::create_dir_all(dir).map_err(|e| StoreError::io(dir, e))?;
    let file_name = path.file_name().and_then(|s| s.to_str()).unwrap_or("file");
    // 같은 파일을 여러 PC·스레드가 동시에 써도 .tmp 이름이 겹치지 않게
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    let tmp = dir.join(format!(
        "{}.{}-{}-{}-{:08x}.tmp",
        file_name,
        safe_file_name(writer_tag),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed),
        nanos
    ));
    {
        let mut f = File::create(&tmp).map_err(|e| StoreError::io(&tmp, e))?;
        f.write_all(bytes).map_err(|e| StoreError::io(&tmp, e))?;
        f.sync_all().map_err(|e| StoreError::io(&tmp, e))?;
    }
    let mut last_err = None;
    for attempt in 0..6 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(Duration::from_millis(80 * (attempt + 1)));
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(StoreError::io(path, last_err.unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_write_replaces_and_leaves_no_tmp() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a/b/c.json");
        write_atomic(&p, b"one", "u").unwrap();
        write_atomic(&p, b"two", "u").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "two");
        let left: Vec<_> = fs::read_dir(p.parent().unwrap()).unwrap().collect();
        assert_eq!(left.len(), 1);
    }

    #[test]
    fn init_creates_layout_and_default_config() {
        let dir = tempfile::tempdir().unwrap();
        let s = Share::new(dir.path());
        s.init().unwrap();
        assert!(dir.path().join("cases").is_dir());
        assert!(dir.path().join("feedback").is_dir());
        let (text, _) = s.read_config().unwrap().unwrap();
        assert!(text.contains("[[code_patterns]]"));
        s.check_writable().unwrap();
    }

    #[test]
    fn missing_root_is_error() {
        let s = Share::new("/definitely/not/here/tdfix");
        assert!(s.init().is_err());
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_file_name("박준서"), "박준서");
        assert_eq!(safe_file_name("a b/c"), "a_b_c");
        assert_eq!(safe_file_name("  "), "unknown");
    }
}
