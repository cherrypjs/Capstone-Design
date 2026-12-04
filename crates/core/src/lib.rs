//! TDFix 검색 코어.
//!
//! GUI·파일 입출력에 의존하지 않는 순수 로직만 둠:
//! - `model`     : 케이스 구조와 입력 검증
//! - `config`    : patterns.toml (에러코드 패턴, 마스킹 규칙, 가중치)
//! - `extract`   : 에러코드 추출
//! - `normalize` : 로그 정규화, 줄 집합 Jaccard
//! - `terms`     : 전문검색 검색어 만들기
//! - `score`     : 점수 계산
//!
//! 클라우드에서 `cargo test` 로 전부 검증할 수 있게 작게 유지.

pub mod config;
pub mod extract;
pub mod model;
pub mod normalize;
pub mod score;
pub mod terms;

pub use config::{Config, ConfigError, Weights, DEFAULT_PATTERNS_TOML};
pub use model::{canonical_code, equip_key, Case, CaseDraft, FieldError, Status};

/// 정규화 로직 버전. 정규화 결과가 바뀌는 수정을 하면 올려서 로컬 인덱스를 다시 만들게 함.
pub const NORMALIZER_VERSION: &str = "n2";

/// 붙여넣은 텍스트 분석 결과 (등록 화면 자동 채움, 검색에 공통으로 씀)
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Analysis {
    /// 추출된 에러코드
    pub codes: Vec<String>,
    /// 정규화된 로그 줄
    pub lines: Vec<String>,
}

pub fn analyze(cfg: &Config, text: &str) -> Analysis {
    Analysis {
        codes: extract::extract_codes(cfg, text),
        lines: normalize::normalize_lines(cfg, text),
    }
}
