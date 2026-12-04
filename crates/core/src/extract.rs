//! 에러코드 추출.
//!
//! 붙여넣은 텍스트에서 config 의 code_patterns 로 에러코드를 뽑음.
//! 정규화(마스킹)보다 먼저 해야 E1023 이 E<N> 으로 뭉개지지 않음.

use crate::config::Config;
use crate::model::canonical_code;

/// 원문에서 찾은 코드 1개의 위치
#[derive(Debug, Clone, PartialEq)]
pub struct CodeSpan {
    pub start: usize,
    pub end: usize,
    /// 표기 통일된 코드 (E1023, ALM102)
    pub code: String,
}

/// 텍스트 안의 모든 코드 위치. 겹치는 매치는 앞쪽·긴 쪽 우선.
pub fn find_code_spans(cfg: &Config, text: &str) -> Vec<CodeSpan> {
    let mut spans: Vec<CodeSpan> = Vec::new();
    for p in &cfg.code_patterns {
        if p.has_code_group {
            for caps in p.re.captures_iter(text) {
                let whole = caps.get(0).unwrap();
                if let Some(g) = caps.name("code") {
                    let code = canonical_code(&format!("{}{}", p.prefix, g.as_str()));
                    if !code.is_empty() {
                        spans.push(CodeSpan { start: whole.start(), end: whole.end(), code });
                    }
                }
            }
        } else {
            for m in p.re.find_iter(text) {
                let code = canonical_code(&format!("{}{}", p.prefix, m.as_str()));
                if !code.is_empty() {
                    spans.push(CodeSpan { start: m.start(), end: m.end(), code });
                }
            }
        }
    }
    // 겹침 제거: 시작 위치 순, 같으면 긴 것 먼저
    spans.sort_by(|a, b| a.start.cmp(&b.start).then(b.end.cmp(&a.end)));
    let mut out: Vec<CodeSpan> = Vec::new();
    for s in spans {
        if let Some(last) = out.last() {
            if s.start < last.end {
                continue;
            }
        }
        out.push(s);
    }
    out
}

/// 텍스트에서 에러코드 목록 (등장 순서, 중복 제거)
pub fn extract_codes(cfg: &Config, text: &str) -> Vec<String> {
    let mut codes: Vec<String> = Vec::new();
    for s in find_code_spans(cfg, text) {
        if !codes.contains(&s.code) {
            codes.push(s.code);
        }
    }
    codes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn extracts_default_patterns() {
        let cfg = Config::default_config();
        let text = "2026-12-04 13:02:11 [ERR] E1023 Bond force over limit\nALM-102 vacuum low, alm 102 again; err_55";
        assert_eq!(extract_codes(&cfg, text), vec!["E1023", "ALM102", "ERR55"]);
    }

    #[test]
    fn ignores_codes_inside_words() {
        let cfg = Config::default_config();
        // 16진수 안의 e100, 지수 표기 등은 코드가 아님
        assert!(extract_codes(&cfg, "addr 0x1e1000 val 1.5E-03 file1023").is_empty());
    }

    #[test]
    fn named_group_and_prefix() {
        let toml = r#"
[[code_patterns]]
maker = "A"
regex = 'error\s*code\s*[:=]?\s*(?P<code>\d{3,5})'
prefix = "E"
"#;
        let cfg = Config::from_toml(toml).unwrap();
        assert_eq!(extract_codes(&cfg, "Error Code: 1023 occurred"), vec!["E1023"]);
    }
}
