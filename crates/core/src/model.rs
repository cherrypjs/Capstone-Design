//! 케이스(조치이력 1건) 모델과 입력 검증.
//!
//! 원본은 공유폴더의 JSON 파일 1개 = 케이스 1건.
//! 메모장으로 열어도 읽히도록 필드명은 영어, 값은 사람이 쓴 그대로 둠.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 처리 상태
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// 해결
    #[default]
    Resolved,
    /// 임시 조치
    Workaround,
    /// 미해결
    Open,
}

impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Status::Resolved => "resolved",
            Status::Workaround => "workaround",
            Status::Open => "open",
        }
    }

    pub fn parse(s: &str) -> Option<Status> {
        let t = s.trim().to_lowercase();
        match t.as_str() {
            "resolved" | "해결" | "완료" | "조치완료" | "close" | "closed" | "done" | "ok" => {
                Some(Status::Resolved)
            }
            "workaround" | "임시" | "임시조치" | "임시 조치" | "보류" => Some(Status::Workaround),
            "open" | "미해결" | "진행" | "진행중" | "진행 중" | "미조치" => Some(Status::Open),
            _ => None,
        }
    }
}

/// 케이스 1건. 파일에 저장되는 형태 그대로.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Case {
    /// ULID. 파일명과 같음
    pub id: String,
    /// 수정할 때마다 +1. 충돌 감지용
    pub rev: u32,
    pub created_at: String,
    pub updated_at: String,
    /// 처음 등록한 사람
    pub author: String,
    /// 마지막으로 수정한 사람 (등록자와 같으면 비워 둠)
    #[serde(skip_serializing_if = "String::is_empty")]
    pub updated_by: String,
    /// 장비 기종 (필수)
    pub equip_model: String,
    /// 호기
    pub equip_unit: String,
    /// 공정
    pub process: String,
    /// 에러코드. 붙여넣은 로그에서 자동 추출, 수정 가능
    pub error_codes: Vec<String>,
    /// 증상 (symptom, raw_log 중 하나는 필수)
    pub symptom: String,
    /// 붙여넣은 로그 원문
    pub raw_log: String,
    /// 원인
    pub cause: String,
    /// 조치 내용 (필수)
    pub action: String,
    /// 교체 부품
    pub parts: Vec<String>,
    /// 다운타임(분)
    pub downtime_min: Option<u32>,
    pub status: Status,
    pub tags: Vec<String>,
    /// 삭제는 표시만
    pub deleted: bool,
    /// 기존 이력 가져오기로 만든 케이스의 원본 행 지문 (중복 가져오기 방지)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import_key: Option<String>,
    /// 이 버전이 모르는 필드 (새 버전이 추가한 필드). 수정해도 지워지지 않게 보존
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

/// 사람이 입력하는 부분만 모은 것 (등록·수정 화면, CSV 가져오기)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct CaseDraft {
    pub equip_model: String,
    pub equip_unit: String,
    pub process: String,
    pub error_codes: Vec<String>,
    pub symptom: String,
    pub raw_log: String,
    pub cause: String,
    pub action: String,
    pub parts: Vec<String>,
    pub downtime_min: Option<u32>,
    pub status: Status,
    pub tags: Vec<String>,
}

/// 입력 오류 1개
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldError {
    pub field: String,
    pub message: String,
}

impl CaseDraft {
    /// 앞뒤 공백 정리, 목록 중복 제거, 에러코드 표기 통일
    pub fn cleaned(&self) -> CaseDraft {
        CaseDraft {
            equip_model: self.equip_model.trim().to_string(),
            equip_unit: self.equip_unit.trim().to_string(),
            process: self.process.trim().to_string(),
            error_codes: dedupe(self.error_codes.iter().map(|c| canonical_code(c))),
            symptom: self.symptom.trim().to_string(),
            raw_log: trim_log(&self.raw_log),
            cause: self.cause.trim().to_string(),
            action: self.action.trim().to_string(),
            parts: dedupe(self.parts.iter().map(|p| p.trim().to_string())),
            downtime_min: self.downtime_min,
            status: self.status,
            tags: dedupe(self.tags.iter().map(|t| t.trim().trim_start_matches('#').to_string())),
        }
    }

    /// 필수 칸 확인. 비어 있으면 화면에 띄울 오류 목록을 돌려줌.
    pub fn validate(&self) -> Result<(), Vec<FieldError>> {
        let mut errs = Vec::new();
        if self.equip_model.trim().is_empty() {
            errs.push(FieldError {
                field: "equip_model".into(),
                message: "장비 기종을 입력하세요".into(),
            });
        }
        if self.symptom.trim().is_empty() && self.raw_log.trim().is_empty() {
            errs.push(FieldError {
                field: "symptom".into(),
                message: "증상이나 로그 원문 중 하나는 입력하세요".into(),
            });
        }
        if self.action.trim().is_empty() {
            errs.push(FieldError {
                field: "action".into(),
                message: "조치 내용을 입력하세요".into(),
            });
        }
        if let Some(m) = self.downtime_min {
            if m > 60 * 24 * 60 {
                errs.push(FieldError {
                    field: "downtime_min".into(),
                    message: "다운타임(분)이 너무 큽니다".into(),
                });
            }
        }
        if errs.is_empty() {
            Ok(())
        } else {
            Err(errs)
        }
    }
}

impl Case {
    /// 새 케이스 생성. id·시각·작성자는 저장소가 정해서 넘겨 줌.
    pub fn new(id: String, now: String, author: String, draft: &CaseDraft) -> Case {
        let d = draft.cleaned();
        Case {
            id,
            rev: 1,
            created_at: now.clone(),
            updated_at: now,
            author,
            updated_by: String::new(),
            equip_model: d.equip_model,
            equip_unit: d.equip_unit,
            process: d.process,
            error_codes: d.error_codes,
            symptom: d.symptom,
            raw_log: d.raw_log,
            cause: d.cause,
            action: d.action,
            parts: d.parts,
            downtime_min: d.downtime_min,
            status: d.status,
            tags: d.tags,
            deleted: false,
            import_key: None,
            extra: BTreeMap::new(),
        }
    }

    /// 수정 내용 반영. rev +1, updated_at 갱신. 모르는 필드(extra)는 그대로 둠.
    pub fn apply(&self, draft: &CaseDraft, now: String, editor: &str) -> Case {
        let d = draft.cleaned();
        let mut c = self.clone();
        c.rev = self.rev + 1;
        c.updated_at = now;
        c.updated_by = if editor == self.author { String::new() } else { editor.to_string() };
        c.equip_model = d.equip_model;
        c.equip_unit = d.equip_unit;
        c.process = d.process;
        c.error_codes = d.error_codes;
        c.symptom = d.symptom;
        c.raw_log = d.raw_log;
        c.cause = d.cause;
        c.action = d.action;
        c.parts = d.parts;
        c.downtime_min = d.downtime_min;
        c.status = d.status;
        c.tags = d.tags;
        c
    }

    pub fn draft(&self) -> CaseDraft {
        CaseDraft {
            equip_model: self.equip_model.clone(),
            equip_unit: self.equip_unit.clone(),
            process: self.process.clone(),
            error_codes: self.error_codes.clone(),
            symptom: self.symptom.clone(),
            raw_log: self.raw_log.clone(),
            cause: self.cause.clone(),
            action: self.action.clone(),
            parts: self.parts.clone(),
            downtime_min: self.downtime_min,
            status: self.status,
            tags: self.tags.clone(),
        }
    }

    /// 저장 경로 (공유폴더 기준 상대경로): cases/2026/12/<id>.json
    /// 등록 시각의 연·월로 폴더를 나눠 폴더 하나에 파일이 너무 몰리지 않게 함.
    pub fn rel_path(&self) -> String {
        let (y, m) = year_month(&self.created_at).unwrap_or_else(|| ("0000".into(), "00".into()));
        format!("cases/{}/{}/{}.json", y, m, self.id)
    }

    /// 파일 내용 (사람이 읽기 좋게 들여쓴 UTF-8 JSON)
    pub fn to_json_pretty(&self) -> String {
        let mut s = serde_json::to_string_pretty(self).expect("Case 직렬화는 실패하지 않음");
        s.push('\n');
        s
    }

    pub fn from_json(text: &str) -> Result<Case, serde_json::Error> {
        // 메모장이 붙이는 BOM 제거
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        serde_json::from_str(text)
    }
}

/// "2026-12-04T13:30:00+09:00" → ("2026", "12")
pub fn year_month(ts: &str) -> Option<(String, String)> {
    let b = ts.as_bytes();
    if b.len() >= 7
        && b[..4].iter().all(|c| c.is_ascii_digit())
        && (b[4] == b'-' || b[4] == b'/' || b[4] == b'.')
        && b[5..7].iter().all(|c| c.is_ascii_digit())
    {
        Some((ts[..4].to_string(), ts[5..7].to_string()))
    } else {
        None
    }
}

/// 에러코드 표기 통일: 대문자, - _ 공백 제거 (ALM-102, alm 102 → ALM102)
pub fn canonical_code(code: &str) -> String {
    code.trim()
        .chars()
        .filter(|c| !matches!(c, '-' | '_' | ' ' | '\t'))
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// 장비 기종·호기 비교용 키: 대문자, 영숫자·한글만 ("WB-A100" ≈ "wb a100", "#3" ≈ "3호기" ≈ "03")
pub fn equip_key(s: &str) -> String {
    let t = s.trim();
    let t = t.strip_suffix("호기").unwrap_or(t);
    let t = t.trim_start_matches('#');
    let k: String = t
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_uppercase())
        .collect();
    if !k.is_empty() && k.chars().all(|c| c.is_ascii_digit()) {
        let z = k.trim_start_matches('0');
        if z.is_empty() { "0".into() } else { z.to_string() }
    } else {
        k
    }
}

fn trim_log(s: &str) -> String {
    // 줄 끝 공백·CR 정리, 앞뒤 빈 줄 제거
    let lines: Vec<&str> = s.lines().map(|l| l.trim_end()).collect();
    let start = lines.iter().position(|l| !l.is_empty()).unwrap_or(lines.len());
    let end = lines.iter().rposition(|l| !l.is_empty()).map(|i| i + 1).unwrap_or(start);
    lines[start..end].join("\n")
}

fn dedupe(items: impl Iterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for it in items {
        if !it.is_empty() && !out.contains(&it) {
            out.push(it);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn draft() -> CaseDraft {
        CaseDraft {
            equip_model: " WB-A100 ".into(),
            error_codes: vec!["e1023".into(), "E1023".into(), "alm-102".into()],
            symptom: "본딩 후 알람 연속 발생".into(),
            action: "Capillary 교체".into(),
            parts: vec!["Capillary".into(), "".into()],
            tags: vec!["#본딩".into()],
            ..Default::default()
        }
    }

    #[test]
    fn validate_requires_three_fields() {
        let errs = CaseDraft::default().validate().unwrap_err();
        let fields: Vec<_> = errs.iter().map(|e| e.field.as_str()).collect();
        assert_eq!(fields, vec!["equip_model", "symptom", "action"]);
        assert!(draft().validate().is_ok());
        // 증상 대신 로그만 있어도 됨
        let mut d = draft();
        d.symptom.clear();
        d.raw_log = "E1023 Bond force over limit".into();
        assert!(d.validate().is_ok());
    }

    #[test]
    fn cleaned_normalizes() {
        let d = draft().cleaned();
        assert_eq!(d.equip_model, "WB-A100");
        assert_eq!(d.error_codes, vec!["E1023", "ALM102"]);
        assert_eq!(d.parts, vec!["Capillary"]);
        assert_eq!(d.tags, vec!["본딩"]);
    }

    #[test]
    fn new_and_apply_track_rev() {
        let c = Case::new("01JE6R".into(), "2026-12-04T13:30:00+09:00".into(), "박준서".into(), &draft());
        assert_eq!(c.rev, 1);
        assert_eq!(c.rel_path(), "cases/2026/12/01JE6R.json");
        let mut d = c.draft();
        d.cause = "Capillary 마모".into();
        let c2 = c.apply(&d, "2026-12-05T09:00:00+09:00".into(), "김철수");
        assert_eq!(c2.rev, 2);
        assert_eq!(c2.created_at, c.created_at);
        assert_eq!(c2.updated_by, "김철수");
        assert_eq!(c2.cause, "Capillary 마모");
    }

    #[test]
    fn json_roundtrip_keeps_unknown_fields() {
        let text = r#"{"id":"X","rev":2,"equip_model":"WB","action":"a","attachments":["p.jpg"],"status":"open"}"#;
        let c = Case::from_json(text).unwrap();
        assert_eq!(c.status, Status::Open);
        assert!(c.extra.contains_key("attachments"));
        let again = Case::from_json(&c.to_json_pretty()).unwrap();
        assert_eq!(again.extra["attachments"], serde_json::json!(["p.jpg"]));
        // BOM 붙은 파일도 읽힘
        assert!(Case::from_json(&format!("\u{feff}{}", text)).is_ok());
    }

    #[test]
    fn equip_key_variants() {
        assert_eq!(equip_key("WB-A100"), equip_key("wb a100"));
        assert_eq!(equip_key("3호기"), "3");
        assert_eq!(equip_key("#03"), "3");
        assert_eq!(canonical_code("alm_102"), "ALM102");
    }

    #[test]
    fn status_parse_korean() {
        assert_eq!(Status::parse("완료"), Some(Status::Resolved));
        assert_eq!(Status::parse("임시조치"), Some(Status::Workaround));
        assert_eq!(Status::parse("미해결"), Some(Status::Open));
        assert_eq!(Status::parse("??"), None);
    }
}
