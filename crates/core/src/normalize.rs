//! 로그 정규화.
//!
//! 시간·숫자·LOT ID·경로처럼 매번 바뀌는 값을 기호로 바꿔 "로그 패턴"만 남김.
//!   원문    2026-12-04 13:02:11 [ERR] E1023 Bond force over limit: 152.3g (LOT AB12345)
//!   정규화  <TS> [err] e1023 bond force over limit: <N>g (lot <LOT>)
//!
//! 순서: 소문자 변환 → 에러코드 보호 → 마스킹 규칙 순서대로 → 공백 정리 → 에러코드 복원

use std::collections::HashSet;

use crate::config::Config;
use crate::extract::find_code_spans;

/// 에러코드를 잠시 숨겨 둘 때 쓰는 표시 (사용자 문자 영역이라 로그에 나올 일 없음)
const GUARD_OPEN: char = '\u{E000}';
const GUARD_CLOSE: char = '\u{E001}';
const GUARD_BASE: u32 = 0xE100;

/// 한 줄 정규화
pub fn normalize_line(cfg: &Config, line: &str) -> String {
    let lower = line.to_lowercase();

    // 1) 에러코드 보호: 코드 자리를 숫자 없는 표시로 바꿔 숫자 규칙에 안 걸리게 함
    let spans = find_code_spans(cfg, &lower);
    let mut guarded = String::with_capacity(lower.len());
    let mut saved: Vec<&str> = Vec::new();
    let mut pos = 0;
    for s in &spans {
        guarded.push_str(&lower[pos..s.start]);
        guarded.push(GUARD_OPEN);
        guarded.push(char::from_u32(GUARD_BASE + saved.len() as u32).unwrap_or(GUARD_OPEN));
        guarded.push(GUARD_CLOSE);
        saved.push(&lower[s.start..s.end]);
        pos = s.end;
    }
    guarded.push_str(&lower[pos..]);

    // 2) 마스킹 규칙 순서대로
    let mut text = guarded;
    for rule in &cfg.mask_rules {
        if rule.re.is_match(&text) {
            text = rule.re.replace_all(&text, rule.replace.as_str()).into_owned();
        }
    }

    // 3) 공백 정리
    let mut collapsed = String::with_capacity(text.len());
    for word in text.split_whitespace() {
        if !collapsed.is_empty() {
            collapsed.push(' ');
        }
        collapsed.push_str(word);
    }

    // 4) 코드 복원
    if saved.is_empty() {
        return collapsed;
    }
    let mut out = String::with_capacity(collapsed.len() + 16);
    let mut chars = collapsed.chars().peekable();
    while let Some(c) = chars.next() {
        if c == GUARD_OPEN {
            let idx = chars.next().map(|i| i as u32 - GUARD_BASE).unwrap_or(0) as usize;
            chars.next(); // GUARD_CLOSE
            if let Some(code) = saved.get(idx) {
                out.push_str(code);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// 줄 비교용 키: 정규화 결과에서 시간 기호를 뺌.
/// 장비 화면에서 복사한 알람 문구는 시간이 없고 로그 파일은 줄 앞에 시간이 붙어 있어서,
/// 시간을 남겨 두면 같은 알람인데도 다른 줄로 취급됨.
pub fn line_key(cfg: &Config, line: &str) -> String {
    let n = normalize_line(cfg, line);
    if !n.contains("<TS>") {
        return n;
    }
    let s = n.replace("<TS>", "").replace("[]", " ").replace("()", " ");
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    s.trim_start_matches(|c: char| matches!(c, '-' | ':' | '|' | ',' | ';' | ' ')).to_string()
}

/// 여러 줄 텍스트 → 줄 비교용 키 목록 (빈 줄·의미 없는 줄 제외, 등장 순서, 중복 제거)
pub fn normalize_lines(cfg: &Config, text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for line in text.lines() {
        let n = line_key(cfg, line);
        if !is_meaningful(&n) {
            continue;
        }
        if seen.insert(n.clone()) {
            out.push(n);
        }
    }
    out
}

/// 글자가 하나도 없는 줄 (<TS> 만 있는 줄, ----- 구분선 등) 은 패턴 비교에서 뺌
fn is_meaningful(norm: &str) -> bool {
    let mut letters = 0;
    let mut in_tag = false;
    for c in norm.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if in_tag => {}
            _ if c.is_alphabetic() => letters += 1,
            _ => {}
        }
    }
    letters >= 2
}

/// 정규화된 줄 집합의 Jaccard 유사도 (0~1)
pub fn jaccard(a: &HashSet<String>, b: &HashSet<String>) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let inter = a.intersection(b).count();
    let union = a.len() + b.len() - inter;
    inter as f64 / union as f64
}

/// 원문 로그에서 정규화 결과가 `targets` 에 들어 있는 줄 번호 (화면 하이라이트용, 0부터)
pub fn matching_line_indices(cfg: &Config, raw: &str, targets: &HashSet<String>) -> Vec<usize> {
    if targets.is_empty() {
        return Vec::new();
    }
    raw.lines()
        .enumerate()
        .filter(|(_, l)| targets.contains(&line_key(cfg, l)))
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    #[test]
    fn plan_example() {
        let cfg = Config::default_config();
        let raw = "2026-12-04 13:02:11 [ERR] E1023 Bond force over limit: 152.3g (LOT AB12345)";
        assert_eq!(
            normalize_line(&cfg, raw),
            "<TS> [err] e1023 bond force over limit: <N>g (lot <LOT>)"
        );
    }

    #[test]
    fn same_pattern_different_values() {
        let cfg = Config::default_config();
        let a = normalize_line(&cfg, "2026-11-30 08:15:42.123 [ERR] E1023 Bond force over limit: 149.0g (LOT CD99881)");
        let b = normalize_line(&cfg, "2026-12-04 13:02:11 [ERR] E1023 Bond force over limit: 152.3g (LOT AB12345)");
        assert_eq!(a, b);
    }

    #[test]
    fn masks_hex_paths_and_keeps_alm_code() {
        let cfg = Config::default_config();
        assert_eq!(
            normalize_line(&cfg, "ALM-102 Vacuum low addr=0x1F3A file C:\\EQ\\log\\run_01.log"),
            "alm-102 vacuum low addr=<HEX> file <PATH>"
        );
        assert_eq!(
            normalize_line(&cfg, "12:01:02 wafer id: W2345-07 map load fail /data/map/w2345.map"),
            "<TS> wafer id: <LOT> map load fail <PATH>"
        );
    }

    #[test]
    fn korean_text_kept() {
        let cfg = Config::default_config();
        assert_eq!(normalize_line(&cfg, "  진공   센서 이상  3회 "), "진공 센서 이상 <N>회");
    }

    #[test]
    fn lines_dedupe_and_skip_noise() {
        let cfg = Config::default_config();
        let text = "2026-12-04 13:02:11\n-----\nE1023 over limit 1\nE1023 over limit 2\n\nmotor stop";
        assert_eq!(normalize_lines(&cfg, text), vec!["e1023 over limit <N>", "motor stop"]);
    }

    #[test]
    fn line_key_ignores_timestamps() {
        let cfg = Config::default_config();
        let with_ts = line_key(&cfg, "[2026-12-04 13:02:11] [ERR] E1023 Bond force over limit: 152.3g");
        let no_ts = line_key(&cfg, "[ERR] E1023 Bond force over limit: 150g");
        let dash = line_key(&cfg, "13:02:11 - [ERR] E1023 Bond force over limit: 149g");
        assert_eq!(with_ts, "[err] e1023 bond force over limit: <N>g");
        assert_eq!(with_ts, no_ts);
        assert_eq!(with_ts, dash);
    }

    #[test]
    fn jaccard_and_highlight() {
        let cfg = Config::default_config();
        let a: HashSet<String> = normalize_lines(&cfg, "x 1 alpha\ny 2 beta\nz gamma").into_iter().collect();
        let b: HashSet<String> = normalize_lines(&cfg, "x 9 alpha\nq delta").into_iter().collect();
        assert!((jaccard(&a, &b) - 0.25).abs() < 1e-9);
        let idx = matching_line_indices(&cfg, "q delta\nnothing here\nx 5 alpha", &a);
        assert_eq!(idx, vec![2]);
    }
}
