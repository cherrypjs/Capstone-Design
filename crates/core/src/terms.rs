//! 전문검색(FTS5 trigram)용 검색어 만들기.
//!
//! trigram 은 3글자 미만 검색어를 MATCH 로 못 찾음 ("진공", "알람" → 0건).
//! 그래서 3글자 이상은 FTS 로, 2글자 한글은 LIKE 로 따로 찾아 합침.
//! 붙여넣은 로그가 길면 단어가 수백 개라서 긴 단어 위주로 일부만 씀.

use crate::config::Config;
use crate::normalize::normalize_line;

/// FTS·LIKE 검색어
#[derive(Debug, Clone, Default, PartialEq)]
pub struct QueryTerms {
    /// FTS5 MATCH 에 OR 로 넣을 검색어 (3글자 이상)
    pub fts: Vec<String>,
    /// LIKE '%..%' 로 찾을 검색어 (2글자 한글)
    pub like: Vec<String>,
    /// 사람이 친 짧은 검색어의 단어들. 케이스가 이 중 몇 개를 담고 있는지(포함 비율)로 본문 점수를 매김.
    /// 붙여 쓴 한글은 겹치는 2글자 조각으로 들어감. 로그 붙여넣기면 비어 있음.
    pub cover: Vec<String>,
}

const MAX_FTS_TERMS: usize = 48;
const MAX_LIKE_TERMS: usize = 8;
const MAX_COVER_TERMS: usize = 16;

/// 로그에 너무 흔해서 검색어로 쓸모없는 단어
const STOPWORDS: &[&str] = &[
    "err", "error", "info", "warn", "warning", "debug", "trace", "the", "and", "for", "with",
    "from", "not", "was", "are", "has", "have", "this", "that", "set", "get", "log", "lot",
];

/// 어디에나 나오는 2글자 한글 ("센서 이상", "알람 발생"). 다른 단어가 있으면 빼고 찾음.
const GENERIC_KO: &[&str] = &["이상", "발생", "현상", "문제", "확인", "관련", "상태", "계속", "자꾸"];

/// 한글 조사. 긴 것부터 떼어 봄.
const PARTICLES: &[&str] = &[
    "에서는", "에서", "으로", "에게", "까지", "부터", "보다", "처럼", "하고", "이랑", "는", "은", "이",
    "가", "을", "를", "의", "에", "로", "와", "과", "도", "만",
];

fn has_hangul(s: &str) -> bool {
    s.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c))
}

fn strip_particle(word: &str) -> &str {
    for p in PARTICLES {
        if let Some(stem) = word.strip_suffix(p) {
            if stem.chars().count() >= 2 {
                return stem;
            }
        }
    }
    word
}

/// 검색창 텍스트 → 검색어
pub fn query_terms(cfg: &Config, text: &str) -> QueryTerms {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return QueryTerms::default();
    }
    let line_count = trimmed.lines().filter(|l| !l.trim().is_empty()).count();
    // 사람이 직접 친 짧은 검색어인지 (로그 붙여넣기와 구분)
    let short_query = trimmed.chars().count() <= 120 && line_count <= 3;

    let mut fts: Vec<String> = Vec::new();
    let mut like: Vec<String> = Vec::new();
    let mut generic: Vec<String> = Vec::new();
    let mut cover: Vec<String> = Vec::new();
    let push = |v: &mut Vec<String>, s: String| {
        if !v.contains(&s) {
            v.push(s);
        }
    };

    // 한 줄짜리 짧은 검색어는 통째로도 찾음 ("진공 센서" 처럼 띄어쓰기 포함 구절)
    if line_count == 1 {
        let phrase: String = trimmed.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
        let n = phrase.chars().count();
        if (3..=60).contains(&n) && phrase.contains(' ') {
            push(&mut fts, phrase);
        }
    }

    for line in trimmed.lines() {
        let norm = normalize_line(cfg, line);
        for tok in norm.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '-')) {
            let tok = tok.trim_matches(|c: char| c == '.' || c == '-' || c == '_');
            if tok.is_empty() {
                continue;
            }
            // <TS>, <N> 같은 마스킹 기호는 대문자로 남아 있음 → 건너뜀
            if tok.chars().any(|c| c.is_ascii_uppercase()) {
                continue;
            }
            if STOPWORDS.contains(&tok) {
                continue;
            }
            let hangul = has_hangul(tok);
            let word = if hangul && short_query { strip_particle(tok) } else { tok };
            let len = word.chars().count();
            if len >= 3 {
                // 숫자만 있는 건 검색어로 안 씀 (어차피 정규화로 <N> 이 됨)
                if word.chars().all(|c| c.is_ascii_digit() || c == '.') {
                    continue;
                }
                push(&mut fts, word.to_string());
                if short_query && !(hangul && len >= 4) {
                    push(&mut cover, word.to_string());
                }
                if hangul && short_query && len >= 4 {
                    // 붙여 쓴 한글 ("진공센서") 은 3글자 조각과 2글자 조각으로도 찾음.
                    // 2글자는 겹치게 자름: "에폭시번짐" → 에폭·폭시·시번·번짐 (2칸씩 끊으면 "번짐" 이 빠짐)
                    let chars: Vec<char> = word.chars().collect();
                    for w in chars.windows(3) {
                        push(&mut fts, w.iter().collect());
                    }
                    for w in chars.windows(2) {
                        let piece: String = w.iter().collect();
                        if GENERIC_KO.contains(&piece.as_str()) {
                            push(&mut generic, piece);
                        } else {
                            push(&mut cover, piece.clone());
                            push(&mut like, piece);
                        }
                    }
                }
            } else if len == 2 && hangul && short_query {
                if GENERIC_KO.contains(&word) {
                    push(&mut generic, word.to_string());
                } else {
                    push(&mut cover, word.to_string());
                    push(&mut like, word.to_string());
                }
            }
        }
    }
    // "이상" 하나만 쳤으면 그거라도 찾음
    if like.is_empty() && fts.iter().all(|t| t.contains(' ')) {
        cover.extend(generic.iter().cloned());
        like = generic;
    }

    // 긴 로그면 긴 단어(더 구체적인 단어) 위주로 자름. 구절은 맨 앞에 유지.
    if fts.len() > MAX_FTS_TERMS {
        let head = fts.first().cloned().filter(|s| s.contains(' '));
        let mut rest: Vec<String> = fts.into_iter().filter(|s| !s.contains(' ')).collect();
        rest.sort_by_key(|s| std::cmp::Reverse(s.chars().count()));
        let mut out: Vec<String> = head.into_iter().collect();
        out.extend(rest.into_iter().take(MAX_FTS_TERMS - out.len()));
        fts = out;
    }
    like.truncate(MAX_LIKE_TERMS);
    cover.truncate(MAX_COVER_TERMS);
    QueryTerms { fts, like, cover }
}

/// FTS5 MATCH 식: "a" OR "b" OR ... (따옴표로 감싸 특수문자 안전하게)
pub fn fts_match_expr(terms: &[String]) -> Option<String> {
    let parts: Vec<String> = terms
        .iter()
        .filter(|t| t.chars().count() >= 3)
        .map(|t| format!("\"{}\"", t.replace('"', "\"\"")))
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" OR "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_korean_query_uses_like_for_two_letter_words() {
        let cfg = Config::default_config();
        let t = query_terms(&cfg, "진공 알람");
        assert_eq!(t.fts, vec!["진공 알람"]);
        assert_eq!(t.like, vec!["진공", "알람"]);
    }

    #[test]
    fn particles_stripped_and_compound_split() {
        let cfg = Config::default_config();
        let t = query_terms(&cfg, "진공센서가 이상");
        assert!(t.fts.contains(&"진공센서".to_string()));
        assert!(t.fts.contains(&"진공센".to_string()));
        assert!(t.like.contains(&"센서".to_string()));
        assert!(!t.like.contains(&"이상".to_string())); // 흔한 말은 다른 단어가 있으면 뺌
        // 붙여 쓴 말은 2글자를 겹치게 잘라 뒤쪽 단어도 들어감
        let t = query_terms(&cfg, "에폭시번짐");
        assert_eq!(t.like, vec!["에폭", "폭시", "시번", "번짐"]);
        assert_eq!(t.cover, vec!["에폭", "폭시", "시번", "번짐"]);
        let t = query_terms(&cfg, "캘리브레이션 오류");
        assert_eq!(t.cover, vec!["캘리", "리브", "브레", "레이", "이션", "오류"]);
        let t = query_terms(&cfg, "모터 이상음");
        assert_eq!(t.cover, vec!["모터", "이상음"]);
    }

    #[test]
    fn log_tokens_skip_placeholders_and_stopwords() {
        let cfg = Config::default_config();
        let t = query_terms(&cfg, "2026-12-04 13:02:11 [ERR] E1023 Bond force over limit: 152.3g (LOT AB12345)\nnext line");
        assert!(t.fts.contains(&"e1023".to_string()));
        assert!(t.fts.contains(&"bond".to_string()));
        assert!(t.fts.contains(&"force".to_string()));
        assert!(!t.fts.iter().any(|s| s.contains("TS") || s == "err" || s == "lot"));
        assert!(t.like.is_empty());
    }

    #[test]
    fn generic_korean_words_dropped_when_others_exist() {
        let cfg = Config::default_config();
        let t = query_terms(&cfg, "진공 센서 이상");
        assert_eq!(t.like, vec!["진공", "센서"]);
        assert_eq!(t.fts, vec!["진공 센서 이상"]); // 구절 일치는 그대로
        let t = query_terms(&cfg, "이상");
        assert_eq!(t.like, vec!["이상"]);
    }

    #[test]
    fn match_expr_quotes() {
        assert_eq!(fts_match_expr(&["ab".into()]), None);
        assert_eq!(
            fts_match_expr(&["bond".into(), "a\"bc".into()]).unwrap(),
            "\"bond\" OR \"a\"\"bc\""
        );
    }
}
