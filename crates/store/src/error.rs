use tdfix_core::{Case, FieldError};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("입력 확인 필요: {}", .0.iter().map(|e| e.message.as_str()).collect::<Vec<_>>().join(", "))]
    Validation(Vec<FieldError>),

    /// 내가 연 뒤 다른 사람이 먼저 수정함. `current` 는 지금 공유폴더에 있는 최신본.
    #[error("다른 사람이 먼저 수정했습니다 (내가 연 버전 {base}, 현재 버전 {})", .current.rev)]
    Conflict { base: u32, current: Box<Case> },

    #[error("케이스를 찾을 수 없습니다: {0}")]
    NotFound(String),

    #[error("공유폴더 접근 오류 ({path}): {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("케이스 파일 형식 오류 ({path}): {message}")]
    BadFile { path: String, message: String },

    #[error("로컬 인덱스 오류: {0}")]
    Db(#[from] rusqlite::Error),

    #[error("설정 오류: {0}")]
    Config(String),

    #[error("{0}")]
    Other(String),
}

impl StoreError {
    pub fn io(path: impl AsRef<std::path::Path>, source: std::io::Error) -> StoreError {
        StoreError::Io { path: path.as_ref().display().to_string(), source }
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;
