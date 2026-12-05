//! 검색: 후보 모으기 → 점수 계산 → 정렬.
//!
//! 1. 코드 추출 (config 패턴)
//! 2. 정규화 (시간·숫자·LOT 마스킹)
//! 3. 후보: 에러코드 정확 일치 ∪ 같은 로그 줄 ∪ FTS5 trigram 상위 N ∪ 2글자 검색어 LIKE
//! 4. 점수 (core::score)
//! 5. 점수순 + 매칭 이유

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use chrono::{DateTime, FixedOffset};
use serde::{Deserialize, Serialize};
use tdfix_core::extract::extract_codes;
use tdfix_core::normalize::{matching_line_indices, normalize_lines};
use tdfix_core::score::{normalize_bm25, score_case, CaseFeatures, QueryFeatures, ScoreBreakdown};
use tdfix_core::terms::{fts_match_expr, query_terms};
use tdfix_core::{canonical_code, equip_key, Status};

use crate::error::Result;
use crate::index::{Index, IndexedRow};

/// 사람이 친 짧은 한글 검색어에서 본문 점수 = 단어 포함 비율 × 0.7 + bm25(후보 안 0~1) × 0.3.
/// bm25 는 후보 안 상대값이라 "에폭시" 만 맞는 짧은 글이 1.0 을 받음 → 포함 비율을 주로 봄.
const COVER_WEIGHT: f64 = 0.7;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SearchQuery {
    /// 붙여넣은 로그·알람 메시지·검색어
    pub text: String,
    /// 장비 필터 (점수 가산, only_model 이면 그 기종만)
    pub equip_model: String,
    pub equip_unit: String,
    pub only_model: bool,
    /// 사용자가 직접 넣은 코드 (텍스트에서 뽑은 것과 합침)
    pub codes: Vec<String>,
    pub limit: Option<usize>,
    /// 결과에서 뺄 케이스 (상세 화면의 "유사 케이스")
    pub exclude_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchHit {
    pub id: String,
    pub rev: u32,
    pub score: ScoreBreakdown,
    pub equip_model: String,
    pub equip_unit: String,
    pub process: String,
    pub error_codes: Vec<String>,
    pub symptom: String,
    pub cause: String,
    pub action: String,
    pub downtime_min: Option<u32>,
    pub status: Status,
    pub created_at: String,
    pub updated_at: String,
    pub author: String,
    pub helpful: u32,
    /// 검색 코드 중 이 케이스에도 있는 것
    pub matched_codes: Vec<String>,
    /// 겹치는 로그 줄 (케이스 원문 기준, 최대 3줄)
    pub matched_lines: Vec<String>,
    pub matched_line_count: usize,
    /// 왜 걸렸는지 (화면 표시용 문장)
    pub reasons: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchResponse {
    /// "search" 또는 검색어가 없을 때 "recent"
    pub mode: String,
    pub hits: Vec<SearchHit>,
    /// 검색어에서 뽑은 코드
    pub codes: Vec<String>,
    /// 정규화된 로그 줄 수
    pub line_count: usize,
    /// 점수 계산한 후보 수
    pub candidates: usize,
    pub took_ms: f64,
}

#[derive(Default)]
struct Cand {
    bm25: Option<f64>,
}

pub fn search(index: &Index, q: &SearchQuery, now: DateTime<FixedOffset>) -> Result<SearchResponse> {
    let t0 = Instant::now();
    let cfg = &index.cfg;
    let opts = &cfg.search;
    let limit = q.limit.unwrap_or(opts.max_results).clamp(1, 500);
    let text = q.text.trim();

    let mut codes = extract_codes(cfg, text);
    for c in &q.codes {
        let c = canonical_code(c);
        if !c.is_empty() && !codes.contains(&c) {
            codes.push(c);
        }
    }
    let lines = normalize_lines(cfg, text);
    let model_key = equip_key(&q.equip_model);
    let unit_key = equip_key(&q.equip_unit);
    let filter_model = if q.only_model && !model_key.is_empty() { Some(model_key.as_str()) } else { None };

    // 검색어가 없으면 최근 케이스 (기종을 골랐으면 그 기종만)
    if text.is_empty() && codes.is_empty() {
        let model_filter = if model_key.is_empty() { None } else { Some(model_key.as_str()) };
        let rids = index.recent(model_filter, limit)?;
        let rows = index.load_rows(&rids)?;
        let hits = rows
            .into_iter()
            .filter(|r| Some(&r.case.id) != q.exclude_id.as_ref())
            .map(|r| to_hit(r, ScoreBreakdown::default(), vec![], vec![], 0, vec![]))
            .collect::<Vec<_>>();
        return Ok(SearchResponse {
            mode: "recent".into(),
            candidates: hits.len(),
            hits,
            codes,
            line_count: 0,
            took_ms: ms(t0),
        });
    }

    // 후보 모으기
    let mut cands: HashMap<i64, Cand> = HashMap::new();
    for rid in index.code_candidates(&codes, filter_model)? {
        cands.entry(rid).or_default();
    }
    for rid in index.line_candidates(&lines, filter_model, opts.line_limit)? {
        cands.entry(rid).or_default();
    }
    let terms = query_terms(cfg, text);
    if let Some(expr) = fts_match_expr(&terms.fts) {
        // 따옴표로 감싸서 문법 오류는 거의 없지만, 혹시 나도 검색 전체가 죽지 않게
        if let Ok(rows) = index.fts_candidates(&expr, filter_model, opts.fts_limit) {
            for (rid, s) in rows {
                cands.entry(rid).or_default().bm25 = Some(s);
            }
        }
    }
    for term in &terms.like {
        for rid in index.like_candidates(term, filter_model, opts.like_limit)? {
            cands.entry(rid).or_default();
        }
    }

    // bm25 → 후보 안에서 0~1
    let with_bm25: Vec<(i64, f64)> = cands.iter().filter_map(|(rid, c)| c.bm25.map(|b| (*rid, b))).collect();
    let normed = normalize_bm25(&with_bm25.iter().map(|x| x.1).collect::<Vec<_>>());
    let bm25_norm: HashMap<i64, f64> = with_bm25.iter().map(|x| x.0).zip(normed).collect();

    let rids: Vec<i64> = cands.keys().copied().collect();
    let rows = index.load_rows(&rids)?;
    let qf = QueryFeatures {
        codes: codes.clone(),
        lines: lines.iter().cloned().collect(),
        model_key: model_key.clone(),
        unit_key: unit_key.clone(),
    };

    // 짧은 한글 검색어(2글자 단어가 있는 경우)만 포함 비율로 매김. 로그·영문은 지금처럼 bm25.
    let use_cover = !terms.like.is_empty() && !terms.cover.is_empty();
    let mut scored = Vec::with_capacity(rows.len());
    for row in rows {
        if Some(&row.case.id) == q.exclude_id.as_ref() {
            continue;
        }
        let bm = bm25_norm.get(&row.rid).copied().unwrap_or(0.0);
        let text_score = if use_cover { COVER_WEIGHT * coverage(&row.case, &terms.cover) + (1.0 - COVER_WEIGHT) * bm } else { bm };
        let s = score_case(
            &cfg.weights,
            &qf,
            &CaseFeatures {
                codes: &row.codes,
                lines: &row.lines,
                model_key: &row.model_key,
                unit_key: &row.unit_key,
                status: row.case.status,
                created_at: &row.case.created_at,
                helpful: row.helpful,
            },
            text_score,
            now,
        );
        if s.breakdown.total < opts.min_score {
            continue;
        }
        scored.push((row, s, text_score));
    }
    let candidates = scored.len();
    scored.sort_by(|a, b| {
        b.1.breakdown
            .total
            .partial_cmp(&a.1.breakdown.total)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.0.case.updated_at.cmp(&a.0.case.updated_at))
    });
    scored.truncate(limit);

    let qlines: HashSet<String> = qf.lines.clone();
    let hits = scored
        .into_iter()
        .map(|(row, s, text_score)| {
            let idx = matching_line_indices(cfg, &row.case.raw_log, &qlines);
            let raw_lines: Vec<&str> = row.case.raw_log.lines().collect();
            let shown: Vec<String> = idx.iter().take(3).filter_map(|i| raw_lines.get(*i)).map(|l| l.to_string()).collect();
            let reasons = reasons(&s.breakdown, &s.matched_codes, s.matched_lines.len(), text_score, &row, cfg.weights.equip_model);
            let n = s.matched_lines.len();
            to_hit(row, s.breakdown, s.matched_codes, shown, n, reasons)
        })
        .collect();

    Ok(SearchResponse {
        mode: "search".into(),
        hits,
        codes,
        line_count: lines.len(),
        candidates,
        took_ms: ms(t0),
    })
}

fn reasons(
    b: &ScoreBreakdown,
    codes: &[String],
    lines: usize,
    text: f64,
    row: &IndexedRow,
    model_weight: f64,
) -> Vec<String> {
    let mut r = Vec::new();
    if !codes.is_empty() {
        r.push(format!("코드 {} 일치", codes.join(", ")));
    }
    if lines > 0 {
        r.push(format!("로그 {}줄 일치", lines));
    }
    if b.equip >= 0.01 {
        r.push(if b.equip > model_weight + 0.01 { "같은 호기".into() } else { "같은 기종".into() });
    }
    if text > 0.0 && b.text >= 0.5 {
        r.push("본문 일치".into());
    }
    if row.helpful > 0 {
        r.push(format!("도움됨 {}", row.helpful));
    }
    match row.case.status {
        Status::Open => r.push("미해결".into()),
        Status::Workaround => r.push("임시 조치".into()),
        Status::Resolved => {}
    }
    r
}

fn to_hit(
    row: IndexedRow,
    score: ScoreBreakdown,
    matched_codes: Vec<String>,
    matched_lines: Vec<String>,
    matched_line_count: usize,
    reasons: Vec<String>,
) -> SearchHit {
    let c = row.case;
    SearchHit {
        id: c.id,
        rev: c.rev,
        score,
        equip_model: c.equip_model,
        equip_unit: c.equip_unit,
        process: c.process,
        error_codes: row.codes,
        symptom: c.symptom,
        cause: c.cause,
        action: c.action,
        downtime_min: c.downtime_min,
        status: c.status,
        created_at: c.created_at,
        updated_at: c.updated_at,
        author: c.author,
        helpful: row.helpful,
        matched_codes,
        matched_lines,
        matched_line_count,
        reasons,
    }
}

/// 검색어 단어 중 케이스 글(기종·코드·증상·원인·조치·로그·부품·태그)에 들어 있는 비율 0~1
fn coverage(c: &tdfix_core::Case, words: &[String]) -> f64 {
    if words.is_empty() {
        return 0.0;
    }
    let doc = [
        c.equip_model.as_str(),
        c.equip_unit.as_str(),
        c.process.as_str(),
        &c.error_codes.join(" "),
        c.symptom.as_str(),
        c.cause.as_str(),
        c.action.as_str(),
        c.raw_log.as_str(),
        &c.parts.join(" "),
        &c.tags.join(" "),
    ]
    .join("\n")
    .to_lowercase();
    words.iter().filter(|w| doc.contains(w.as_str())).count() as f64 / words.len() as f64
}

fn ms(t0: Instant) -> f64 {
    (t0.elapsed().as_secs_f64() * 10000.0).round() / 10.0
}
