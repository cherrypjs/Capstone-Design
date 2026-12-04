//! "도움됨" 기록. feedback/<사용자>.jsonl 에 한 줄씩 추가만 함.
//! 같은 사람이 같은 케이스를 같은 날 여러 번 눌러도 1번으로 셈.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FeedbackRecord {
    pub case_id: String,
    /// 누른 시각 (RFC3339)
    pub ts: String,
    /// 그때 검색한 에러코드 (나중에 가중치 튜닝용)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub codes: Vec<String>,
}

impl FeedbackRecord {
    pub fn day(&self) -> String {
        self.ts.chars().take(10).collect()
    }
}

/// 깨진 줄은 건너뜀
pub fn parse_feedback(text: &str) -> Vec<FeedbackRecord> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| serde_json::from_str::<FeedbackRecord>(l.trim_start_matches('\u{feff}')).ok())
        .filter(|r| !r.case_id.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_skips_bad_lines() {
        let text = "{\"case_id\":\"A\",\"ts\":\"2026-12-04T10:00:00+09:00\"}\nnot json\n\n{\"case_id\":\"B\",\"ts\":\"2026-12-05T10:00:00+09:00\",\"codes\":[\"E1\"]}\n";
        let r = parse_feedback(text);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].day(), "2026-12-04");
        assert_eq!(r[1].codes, vec!["E1"]);
    }
}
