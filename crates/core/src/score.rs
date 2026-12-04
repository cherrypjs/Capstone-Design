//! 점수 계산 (100점 만점).
//!
//! | 항목            | 점수   | 계산                                  |
//! |-----------------|--------|---------------------------------------|
//! | 에러코드 일치   | 0~40   | 입력 코드 중 일치 비율                |
//! | 장비            | 0~15   | 기종 일치 10, 호기까지 일치 +5        |
//! | 로그 패턴 유사도| 0~25   | 정규화된 줄 집합의 Jaccard            |
//! | 전문검색        | 0~15   | bm25 를 후보 안에서 0~1 로 환산       |
//! | 도움됨          | 0~5    | 도움됨 횟수                           |
//! | 감점            | 최대-10| 미해결 -5, 오래된 케이스 최대 -5      |
//!
//! 가중치는 config 의 [weights] 에서 조정.

use std::collections::HashSet;

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};

use crate::config::Weights;
use crate::model::Status;

/// 검색어 쪽 특징
#[derive(Debug, Clone, Default)]
pub struct QueryFeatures {
    /// 표기 통일된 에러코드
    pub codes: Vec<String>,
    /// 정규화된 로그 줄 집합
    pub lines: HashSet<String>,
    /// equip_key() 적용한 기종 (비어 있으면 장비 점수 없음)
    pub model_key: String,
    pub unit_key: String,
}

/// 케이스 쪽 특징 (인덱스에서 읽어 옴)
#[derive(Debug, Clone)]
pub struct CaseFeatures<'a> {
    pub codes: &'a [String],
    pub lines: &'a HashSet<String>,
    pub model_key: &'a str,
    pub unit_key: &'a str,
    pub status: Status,
    pub created_at: &'a str,
    pub helpful: u32,
}

/// 항목별 점수 (화면에서 "왜 이 순위인지" 보여줄 때 씀)
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ScoreBreakdown {
    pub code: f64,
    pub equip: f64,
    pub pattern: f64,
    pub text: f64,
    pub helpful: f64,
    /// 감점 (양수로 저장, 합계에서 뺌)
    pub penalty: f64,
    pub total: f64,
}

/// 점수와 매칭 이유
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Scored {
    pub breakdown: ScoreBreakdown,
    pub matched_codes: Vec<String>,
    pub matched_lines: Vec<String>,
}

fn round1(x: f64) -> f64 {
    (x * 10.0).round() / 10.0
}

/// 케이스 1건 점수 계산.
/// `text_score` 는 저장소가 후보 안에서 0~1 로 환산한 전문검색 점수.
pub fn score_case(
    w: &Weights,
    q: &QueryFeatures,
    c: &CaseFeatures,
    text_score: f64,
    now: DateTime<FixedOffset>,
) -> Scored {
    // 에러코드: 입력 코드 중 몇 개가 케이스에 있는지
    let matched_codes: Vec<String> = q
        .codes
        .iter()
        .filter(|qc| c.codes.iter().any(|cc| cc == *qc))
        .cloned()
        .collect();
    let code = if q.codes.is_empty() {
        0.0
    } else {
        w.code * matched_codes.len() as f64 / q.codes.len() as f64
    };

    // 장비: 기종 일치 + 호기까지 일치
    let mut equip = 0.0;
    if !q.model_key.is_empty() && q.model_key == c.model_key {
        equip += w.equip_model;
        if !q.unit_key.is_empty() && q.unit_key == c.unit_key {
            equip += w.equip_unit;
        }
    }

    // 로그 패턴: 정규화된 줄 집합 Jaccard
    let mut matched_lines: Vec<String> = q.lines.intersection(c.lines).cloned().collect();
    matched_lines.sort();
    let pattern = if q.lines.is_empty() || c.lines.is_empty() {
        0.0
    } else {
        let union = q.lines.len() + c.lines.len() - matched_lines.len();
        w.pattern * matched_lines.len() as f64 / union as f64
    };

    let text = w.text * text_score.clamp(0.0, 1.0);

    let helpful = (c.helpful as f64 * w.helpful_per_vote).min(w.helpful_max);

    // 감점: 미해결 + 오래된 케이스
    let mut penalty = 0.0;
    if c.status == Status::Open {
        penalty += w.open_penalty;
    }
    if let Ok(created) = DateTime::parse_from_rfc3339(c.created_at) {
        let days = (now - created).num_days().max(0) as f64;
        penalty += (days / 365.25 * w.age_penalty_per_year).min(w.age_penalty_max);
    }

    let total = (code + equip + pattern + text + helpful - penalty).clamp(0.0, 100.0);
    Scored {
        breakdown: ScoreBreakdown {
            code: round1(code),
            equip: round1(equip),
            pattern: round1(pattern),
            text: round1(text),
            helpful: round1(helpful),
            penalty: round1(penalty),
            total: round1(total),
        },
        matched_codes,
        matched_lines,
    }
}

/// bm25 값들(FTS5 는 작을수록 좋은 음수) → 후보 안에서 0~1 (가장 좋은 것이 1)
pub fn normalize_bm25(raw: &[f64]) -> Vec<f64> {
    let best = raw.iter().cloned().fold(0.0_f64, |acc, x| acc.max(-x));
    if best <= 0.0 {
        return vec![0.0; raw.len()];
    }
    raw.iter().map(|x| ((-x) / best).clamp(0.0, 1.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<FixedOffset> {
        DateTime::parse_from_rfc3339("2026-12-04T12:00:00+09:00").unwrap()
    }

    fn set(xs: &[&str]) -> HashSet<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn full_match_scores_high() {
        let w = Weights::default();
        let q = QueryFeatures {
            codes: vec!["E1023".into()],
            lines: set(&["a", "b"]),
            model_key: "WBA100".into(),
            unit_key: "3".into(),
        };
        let codes = vec!["E1023".to_string()];
        let lines = set(&["a", "b"]);
        let c = CaseFeatures {
            codes: &codes,
            lines: &lines,
            model_key: "WBA100",
            unit_key: "3",
            status: Status::Resolved,
            created_at: "2026-12-01T09:00:00+09:00",
            helpful: 10,
        };
        let s = score_case(&w, &q, &c, 1.0, now());
        assert_eq!(s.breakdown.code, 40.0);
        assert_eq!(s.breakdown.equip, 15.0);
        assert_eq!(s.breakdown.pattern, 25.0);
        assert_eq!(s.breakdown.text, 15.0);
        assert_eq!(s.breakdown.helpful, 5.0);
        assert_eq!(s.breakdown.total, 100.0);
        assert_eq!(s.matched_codes, vec!["E1023"]);
    }

    #[test]
    fn partial_and_penalties() {
        let w = Weights::default();
        let q = QueryFeatures {
            codes: vec!["E1023".into(), "ALM102".into()],
            lines: set(&["a", "b", "c"]),
            model_key: "WBA100".into(),
            unit_key: "5".into(),
        };
        let codes = vec!["E1023".to_string()];
        let lines = set(&["a"]);
        let c = CaseFeatures {
            codes: &codes,
            lines: &lines,
            model_key: "WBA100",
            unit_key: "3",
            status: Status::Open,
            created_at: "2022-12-04T12:00:00+09:00",
            helpful: 0,
        };
        let s = score_case(&w, &q, &c, 0.5, now());
        assert_eq!(s.breakdown.code, 20.0);
        assert_eq!(s.breakdown.equip, 10.0); // 호기 불일치
        assert!((s.breakdown.pattern - 8.3).abs() < 0.05); // 1/3 × 25
        assert_eq!(s.breakdown.text, 7.5);
        // 미해결 5 + 4년 ≈ 4.0
        assert!((s.breakdown.penalty - 9.0).abs() < 0.11);
    }

    #[test]
    fn unit_without_model_does_not_count() {
        let w = Weights::default();
        let q = QueryFeatures { unit_key: "3".into(), ..Default::default() };
        let codes: Vec<String> = vec![];
        let lines = HashSet::new();
        let c = CaseFeatures {
            codes: &codes,
            lines: &lines,
            model_key: "X",
            unit_key: "3",
            status: Status::Resolved,
            created_at: "",
            helpful: 0,
        };
        assert_eq!(score_case(&w, &q, &c, 0.0, now()).breakdown.total, 0.0);
    }

    #[test]
    fn bm25_normalization() {
        assert_eq!(normalize_bm25(&[-4.0, -2.0, 0.0]), vec![1.0, 0.5, 0.0]);
        assert_eq!(normalize_bm25(&[]), Vec::<f64>::new());
        assert_eq!(normalize_bm25(&[0.0]), vec![0.0]);
    }
}
