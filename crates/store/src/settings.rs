//! PC별 로컬 설정 (%LOCALAPPDATA%\TDFix\settings.toml): 공유폴더 경로, 사용자명.

use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::error::{Result, StoreError};
use crate::share::write_atomic;

/// 로컬 데이터 폴더. 개발·테스트 때는 TDFIX_LOCAL_DIR 환경변수로 바꿀 수 있음.
pub fn local_dir() -> PathBuf {
    if let Ok(p) = std::env::var("TDFIX_LOCAL_DIR") {
        if !p.trim().is_empty() {
            return PathBuf::from(p);
        }
    }
    dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")).join("TDFix")
}

pub fn settings_path() -> PathBuf {
    local_dir().join("settings.toml")
}

/// 검색 인덱스 (지워도 공유폴더에서 다시 만드는 캐시)
pub fn index_path() -> PathBuf {
    local_dir().join("index.sqlite")
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// 공유폴더 경로 (예: \\NAS\TDFix)
    pub share_root: String,
    /// 케이스 작성자로 기록될 이름
    pub user_name: String,
}

impl Settings {
    pub fn is_configured(&self) -> bool {
        !self.share_root.trim().is_empty() && !self.user_name.trim().is_empty()
    }

    /// 없으면 빈 설정 (첫 실행 → 설정 화면)
    pub fn load() -> Settings {
        Settings::load_from(&settings_path())
    }

    pub fn load_from(path: &std::path::Path) -> Settings {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(text.strip_prefix('\u{feff}').unwrap_or(&text)).unwrap_or_default(),
            Err(_) => Settings::default(),
        }
    }

    pub fn save(&self) -> Result<()> {
        self.save_to(&settings_path())
    }

    pub fn save_to(&self, path: &std::path::Path) -> Result<()> {
        let text = toml::to_string_pretty(self).map_err(|e| StoreError::Other(e.to_string()))?;
        let body = format!("# TDFix 로컬 설정 (이 PC 전용)\n{}", text);
        write_atomic(path, body.as_bytes(), "settings")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("settings.toml");
        assert!(!Settings::load_from(&p).is_configured());
        let s = Settings { share_root: r"\\NAS\TDFix".into(), user_name: "박준서".into() };
        s.save_to(&p).unwrap();
        assert_eq!(Settings::load_from(&p), s);
    }
}
