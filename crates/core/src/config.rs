//! 패턴 설정 (config/patterns.toml) 읽기와 정규식 컴파일.
//!
//! 에러코드 패턴·마스킹 규칙·점수 가중치를 코드 밖으로 빼서
//! 장비가 추가돼도 프로그램 수정 없이 설정 파일만 고치면 되게 함.

use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};

/// 기본 설정 파일 원문. 공유폴더에 config/patterns.toml 이 없으면 이걸 써서 만들어 둠.
pub const DEFAULT_PATTERNS_TOML: &str = include_str!("../default_patterns.toml");

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("patterns.toml 문법 오류: {0}")]
    Toml(#[from] toml::de::Error),
    #[error("정규식 오류 ({what}): {err}")]
    Regex { what: String, err: regex::Error },
}

/// 에러코드 추출 패턴 1개
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodePatternDef {
    #[serde(default)]
    pub maker: String,
    pub regex: String,
    #[serde(default)]
    pub prefix: String,
}

/// 마스킹 규칙 1개
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaskRuleDef {
    #[serde(default)]
    pub name: String,
    pub regex: String,
    pub replace: String,
}

/// 점수 가중치. 합계 100점 기준.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Weights {
    pub code: f64,
    pub equip_model: f64,
    pub equip_unit: f64,
    pub pattern: f64,
    pub text: f64,
    pub helpful_per_vote: f64,
    pub helpful_max: f64,
    pub open_penalty: f64,
    pub age_penalty_per_year: f64,
    pub age_penalty_max: f64,
}

impl Default for Weights {
    fn default() -> Self {
        Weights {
            code: 40.0,
            equip_model: 10.0,
            equip_unit: 5.0,
            pattern: 25.0,
            text: 15.0,
            helpful_per_vote: 1.0,
            helpful_max: 5.0,
            open_penalty: 5.0,
            age_penalty_per_year: 1.0,
            age_penalty_max: 5.0,
        }
    }
}

/// 검색 옵션
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct SearchOptions {
    pub fts_limit: usize,
    pub like_limit: usize,
    pub line_limit: usize,
    pub min_score: f64,
    pub max_results: usize,
}

impl Default for SearchOptions {
    fn default() -> Self {
        SearchOptions {
            fts_limit: 200,
            like_limit: 200,
            line_limit: 200,
            min_score: 3.0,
            max_results: 50,
        }
    }
}

/// patterns.toml 원본 구조
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PatternFile {
    #[serde(default)]
    pub code_patterns: Vec<CodePatternDef>,
    #[serde(default)]
    pub mask_rules: Vec<MaskRuleDef>,
    #[serde(default)]
    pub weights: Weights,
    #[serde(default)]
    pub search: SearchOptions,
}

#[derive(Debug, Clone)]
pub struct CodePattern {
    pub maker: String,
    pub re: Regex,
    pub prefix: String,
    /// (?P<code>...) 그룹이 있는지
    pub has_code_group: bool,
}

#[derive(Debug, Clone)]
pub struct MaskRule {
    pub name: String,
    pub re: Regex,
    pub replace: String,
}

/// 컴파일된 설정. 검색·등록 내내 이것 하나만 들고 다님.
#[derive(Debug, Clone)]
pub struct Config {
    pub code_patterns: Vec<CodePattern>,
    pub mask_rules: Vec<MaskRule>,
    pub weights: Weights,
    pub search: SearchOptions,
    /// 설정 원문 해시. 바뀌면 인덱스를 다시 만들어야 함.
    pub fingerprint: String,
}

impl Config {
    /// TOML 문자열에서 설정을 만듦
    pub fn from_toml(text: &str) -> Result<Config, ConfigError> {
        let file: PatternFile = toml::from_str(text)?;
        Config::compile(&file, fingerprint(text))
    }

    /// 내장 기본 설정
    pub fn default_config() -> Config {
        Config::from_toml(DEFAULT_PATTERNS_TOML).expect("내장 기본 설정은 항상 올바름")
    }

    pub fn compile(file: &PatternFile, fingerprint: String) -> Result<Config, ConfigError> {
        let mut code_patterns = Vec::new();
        for (i, def) in file.code_patterns.iter().enumerate() {
            let re = RegexBuilder::new(&def.regex)
                .case_insensitive(true)
                .build()
                .map_err(|err| ConfigError::Regex {
                    what: format!("code_patterns #{} ({})", i + 1, def.regex),
                    err,
                })?;
            let has_code_group = re.capture_names().any(|n| n == Some("code"));
            code_patterns.push(CodePattern {
                maker: def.maker.clone(),
                re,
                prefix: def.prefix.clone(),
                has_code_group,
            });
        }
        let mut mask_rules = Vec::new();
        for (i, def) in file.mask_rules.iter().enumerate() {
            // 원문을 소문자로 바꾼 뒤 적용하므로 대소문자 구분 모드로 컴파일.
            // 그래야 이미 바꿔 넣은 <TS>, <N> 같은 대문자 기호를 뒤 규칙이 다시 건드리지 않음.
            let re = Regex::new(&def.regex).map_err(|err| ConfigError::Regex {
                what: format!("mask_rules #{} {} ({})", i + 1, def.name, def.regex),
                err,
            })?;
            mask_rules.push(MaskRule {
                name: def.name.clone(),
                re,
                replace: def.replace.clone(),
            });
        }
        Ok(Config {
            code_patterns,
            mask_rules,
            weights: file.weights.clone(),
            search: file.search.clone(),
            fingerprint,
        })
    }
}

/// 버전이 바뀌어도 값이 같은 간단한 해시 (FNV-1a 64비트).
/// std 의 DefaultHasher 는 Rust 버전마다 결과가 달라질 수 있어서 직접 구현.
pub fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// 설정 원문 지문. 정규화 결과에 영향을 주는 로직 버전도 섞음.
pub fn fingerprint(text: &str) -> String {
    format!("{}-{:016x}", crate::NORMALIZER_VERSION, fnv1a64(text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_compiles() {
        let c = Config::default_config();
        assert!(c.code_patterns.len() >= 2);
        assert!(c.mask_rules.len() >= 5);
        assert_eq!(c.weights.code, 40.0);
        assert_eq!(c.search.fts_limit, 200);
    }

    #[test]
    fn bad_regex_reports_which_rule() {
        let err = Config::from_toml("[[code_patterns]]\nregex = '('\n").unwrap_err();
        assert!(err.to_string().contains("code_patterns #1"));
    }

    #[test]
    fn missing_sections_use_defaults() {
        let c = Config::from_toml("").unwrap();
        assert!(c.code_patterns.is_empty());
        assert_eq!(c.weights, Weights::default());
    }
}
