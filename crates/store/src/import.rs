//! 기존 조치이력 CSV 가져오기 (빈 DB면 아무도 안 쓰므로 초기 데이터 확보용).
//!
//! - 인코딩: UTF-8(BOM 포함) → CP949 → UTF-8(깨진 글자 대체) 순서로 시도. UTF-16(엑셀 "유니코드 텍스트")도 읽음
//! - 구분자: 첫 줄에서 쉼표·탭·세미콜론 중 많은 것
//! - 열 이름: 한글/영문 별칭으로 자동 매핑 (예: "조치내용" → action, "다운타임(분)" → downtime_min)
//! - 같은 행을 두 번 가져와도 중복 생성 안 됨 (행 지문 import_key)

use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone};
use regex::Regex;
use serde::{Deserialize, Serialize};
use tdfix_core::config::fnv1a64;
use tdfix_core::extract::extract_codes;
use tdfix_core::{CaseDraft, Config, Status};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ImportOptions {
    /// 장비 기종 열이 없거나 비었을 때 넣을 값
    pub default_model: String,
    /// true 면 저장하지 않고 결과만 미리 보기
    pub dry_run: bool,
}

/// CSV 한 행을 해석한 결과
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportedRow {
    pub row: usize,
    pub draft: CaseDraft,
    /// RFC3339 (날짜 열이 없으면 None → 가져온 시각)
    pub created_at: Option<String>,
    pub author: Option<String>,
    pub import_key: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportIssue {
    pub row: usize,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImportReport {
    pub encoding: String,
    pub delimiter: String,
    pub total_rows: usize,
    pub imported: usize,
    pub skipped_duplicate: usize,
    pub failed: Vec<ImportIssue>,
    /// (CSV 열 이름, 매핑된 필드)
    pub mapping: Vec<(String, String)>,
    /// 매핑 안 된 열 (태그로 들어가지 않음, 무시)
    pub unmapped: Vec<String>,
    /// 미리 보기 (처음 5건)
    pub preview: Vec<ImportedRow>,
    pub dry_run: bool,
}

/// 필드별 열 이름 별칭 (소문자, 공백·_·-·괄호 내용 제거 후 비교)
const ALIASES: &[(&str, &[&str])] = &[
    ("created_at", &["날짜", "일자", "발생일", "발생일자", "발생일시", "일시", "등록일", "작성일", "조치일", "date", "datetime", "created", "createdat"]),
    ("equip_model", &["장비", "기종", "장비기종", "설비", "설비명", "모델", "장비명", "장비모델", "model", "equipment", "equipmodel", "equip"]),
    ("equip_unit", &["호기", "장비번호", "설비번호", "호기번호", "unit", "equipunit", "eqpid", "eqp"]),
    ("process", &["공정", "공정명", "process"]),
    ("error_codes", &["에러코드", "에러", "알람코드", "알람번호", "코드", "오류코드", "errorcode", "errorcodes", "alarm", "alarmcode", "code", "codes"]),
    ("symptom", &["증상", "현상", "문제", "내용", "고장내용", "에러내용", "알람내용", "고장현상", "symptom", "description", "problem"]),
    ("raw_log", &["로그", "로그원문", "원문", "메시지", "알람메시지", "log", "rawlog", "message"]),
    ("cause", &["원인", "고장원인", "발생원인", "cause", "rootcause"]),
    ("action", &["조치", "조치내용", "조치사항", "처리", "처리내용", "대책", "조치결과", "action", "solution", "fix"]),
    ("parts", &["부품", "교체부품", "사용부품", "교체품", "parts", "part"]),
    ("downtime_min", &["다운타임", "정지시간", "비가동", "비가동시간", "소요시간", "조치시간", "downtime", "downtimemin", "duration"]),
    ("status", &["상태", "진행상태", "처리상태", "결과", "status"]),
    ("tags", &["태그", "분류", "구분", "유형", "tags", "tag", "category"]),
    ("author", &["작성자", "담당자", "조치자", "등록자", "엔지니어", "author", "writer", "engineer"]),
];

fn header_key(h: &str) -> String {
    // 괄호 안 단위 표기 제거: "다운타임(분)" → "다운타임"
    let mut s = String::new();
    let mut depth = 0;
    for c in h.trim().trim_start_matches('\u{feff}').chars() {
        match c {
            '(' | '[' | '（' => depth += 1,
            ')' | ']' | '）' => depth = (depth - 1).max(0),
            _ if depth > 0 => {}
            _ if c.is_whitespace() || c == '_' || c == '-' || c == '.' => {}
            _ => s.extend(c.to_lowercase()),
        }
    }
    s
}

fn field_for(header: &str) -> Option<&'static str> {
    let k = header_key(header);
    ALIASES.iter().find(|(_, names)| names.contains(&k.as_str())).map(|(f, _)| *f)
}

/// 바이트 → 문자열. 반환: (텍스트, 인코딩 이름)
pub fn decode(bytes: &[u8]) -> (String, &'static str) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return (String::from_utf8_lossy(rest).into_owned(), "utf-8-sig");
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let (t, _, _) = encoding_rs::UTF_16LE.decode(bytes);
        return (t.into_owned(), "utf-16le");
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        let (t, _, _) = encoding_rs::UTF_16BE.decode(bytes);
        return (t.into_owned(), "utf-16be");
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return (s.to_string(), "utf-8");
    }
    let (t, _, had_errors) = encoding_rs::EUC_KR.decode(bytes);
    if !had_errors {
        return (t.into_owned(), "cp949");
    }
    (String::from_utf8_lossy(bytes).into_owned(), "utf-8 (깨진 글자 대체)")
}

fn sniff_delimiter(text: &str) -> u8 {
    let first = text.lines().next().unwrap_or("");
    let counts = [(b',', first.matches(',').count()), (b'\t', first.matches('\t').count()), (b';', first.matches(';').count())];
    counts.iter().max_by_key(|c| c.1).filter(|c| c.1 > 0).map(|c| c.0).unwrap_or(b',')
}

/// "45", "45분", "1시간 30분", "1h30m", "1:30", "90 min", "1.5h" → 분
pub fn parse_minutes(s: &str) -> Option<u32> {
    let t = s.trim().to_lowercase().replace(' ', "");
    if t.is_empty() || t == "-" {
        return None;
    }
    if let Some((h, m)) = t.split_once(':') {
        if let (Ok(h), Ok(m)) = (h.parse::<u32>(), m.parse::<u32>()) {
            return Some(h * 60 + m);
        }
    }
    if let Ok(v) = t.parse::<f64>() {
        return (v >= 0.0).then(|| v.round() as u32);
    }
    let re = Regex::new(r"(\d+(?:\.\d+)?)(시간|hours|hour|hrs|hr|h|분|minutes|minute|mins|min|m)").ok()?;
    let mut total = 0.0;
    let mut found = false;
    for c in re.captures_iter(&t) {
        let v: f64 = c[1].parse().ok()?;
        let unit = &c[2];
        total += if matches!(unit, "시간" | "hours" | "hour" | "hrs" | "hr" | "h") { v * 60.0 } else { v };
        found = true;
    }
    found.then(|| total.round() as u32)
}

/// 여러 날짜 형식 → RFC3339 (로컬 시간대)
pub fn parse_date(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(t) {
        return Some(dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true));
    }
    // 엑셀 날짜 일련번호 (1900 체계)
    if let Ok(serial) = t.parse::<f64>() {
        if (20000.0..80000.0).contains(&serial) {
            let base = NaiveDate::from_ymd_opt(1899, 12, 30)?.and_hms_opt(0, 0, 0)?;
            let secs = (serial * 86400.0).round() as i64;
            let ndt = base + chrono::Duration::seconds(secs);
            return local_rfc3339(ndt);
        }
        return None;
    }
    let norm: String = t.replace(['/', '.'], "-").replace('T', " ");
    let norm = norm.trim_end_matches('-').to_string();
    for f in ["%Y-%m-%d %H:%M:%S", "%Y-%m-%d %H:%M", "%Y-%m-%d %H:%M:%S%.f"] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(&norm, f) {
            return local_rfc3339(ndt);
        }
    }
    for f in ["%Y-%m-%d", "%Y-%m-%d %a", "%y-%m-%d"] {
        if let Ok(d) = NaiveDate::parse_from_str(&norm, f) {
            return local_rfc3339(d.and_hms_opt(0, 0, 0)?);
        }
    }
    // "2026년 12월 4일"
    let re = Regex::new(r"(\d{4})\s*년\s*(\d{1,2})\s*월\s*(\d{1,2})\s*일").ok()?;
    if let Some(c) = re.captures(t) {
        let d = NaiveDate::from_ymd_opt(c[1].parse().ok()?, c[2].parse().ok()?, c[3].parse().ok()?)?;
        return local_rfc3339(d.and_hms_opt(0, 0, 0)?);
    }
    None
}

fn local_rfc3339(ndt: NaiveDateTime) -> Option<String> {
    Local
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn split_list(s: &str) -> Vec<String> {
    s.split([',', ';', '/', '\n', '|', '、'])
        .map(|x| x.trim().to_string())
        .filter(|x| !x.is_empty())
        .collect()
}

/// CSV 해석 (저장은 안 함). 저장은 Store::import_csv 가 함.
pub fn parse_csv(bytes: &[u8], opts: &ImportOptions, cfg: &Config) -> (Vec<ImportedRow>, ImportReport) {
    let (text, encoding) = decode(bytes);
    let delim = sniff_delimiter(&text);
    let mut report = ImportReport {
        encoding: encoding.to_string(),
        delimiter: match delim {
            b'\t' => "탭".into(),
            b';' => ";".into(),
            _ => ",".into(),
        },
        dry_run: opts.dry_run,
        ..Default::default()
    };
    let mut rdr = csv::ReaderBuilder::new()
        .delimiter(delim)
        .flexible(true)
        .has_headers(true)
        .from_reader(text.as_bytes());
    let headers: Vec<String> = match rdr.headers() {
        Ok(h) => h.iter().map(|s| s.to_string()).collect(),
        Err(e) => {
            report.failed.push(ImportIssue { row: 1, message: format!("머리글을 읽을 수 없음: {e}") });
            return (Vec::new(), report);
        }
    };
    // 열 → 필드 (같은 필드가 여러 열이면 첫 열만)
    let mut col_field: Vec<Option<&'static str>> = Vec::new();
    let mut used: Vec<&'static str> = Vec::new();
    for h in &headers {
        match field_for(h) {
            Some(f) if !used.contains(&f) => {
                used.push(f);
                col_field.push(Some(f));
                report.mapping.push((h.clone(), f.to_string()));
            }
            _ => {
                col_field.push(None);
                if !h.trim().is_empty() {
                    report.unmapped.push(h.clone());
                }
            }
        }
    }
    if !used.contains(&"action") {
        report.failed.push(ImportIssue {
            row: 1,
            message: "조치 내용 열을 찾지 못했습니다 (예: 조치, 조치내용, action)".into(),
        });
        return (Vec::new(), report);
    }

    let mut rows = Vec::new();
    for (i, rec) in rdr.records().enumerate() {
        let row_no = i + 2; // 머리글이 1행
        let rec = match rec {
            Ok(r) => r,
            Err(e) => {
                report.failed.push(ImportIssue { row: row_no, message: e.to_string() });
                continue;
            }
        };
        if rec.iter().all(|v| v.trim().is_empty()) {
            continue;
        }
        report.total_rows += 1;
        let mut d = CaseDraft::default();
        let mut created_at = None;
        let mut author = None;
        let mut status_raw = String::new();
        for (ci, val) in rec.iter().enumerate() {
            let Some(Some(field)) = col_field.get(ci) else { continue };
            let v = val.trim();
            match *field {
                "created_at" => {
                    created_at = parse_date(v);
                    if created_at.is_none() && !v.is_empty() {
                        report.failed.push(ImportIssue {
                            row: row_no,
                            message: format!("날짜 형식을 몰라 가져온 시각으로 넣음: {v}"),
                        });
                    }
                }
                "equip_model" => d.equip_model = v.to_string(),
                "equip_unit" => d.equip_unit = v.to_string(),
                "process" => d.process = v.to_string(),
                "error_codes" => d.error_codes = split_list(v),
                "symptom" => d.symptom = v.to_string(),
                "raw_log" => d.raw_log = v.to_string(),
                "cause" => d.cause = v.to_string(),
                "action" => d.action = v.to_string(),
                "parts" => d.parts = split_list(v),
                "downtime_min" => d.downtime_min = parse_minutes(v),
                "status" => status_raw = v.to_string(),
                "tags" => d.tags = split_list(v),
                "author" => author = Some(v.to_string()).filter(|s| !s.is_empty()),
                _ => {}
            }
        }
        if d.equip_model.trim().is_empty() {
            d.equip_model = opts.default_model.clone();
        }
        d.status = Status::parse(&status_raw).unwrap_or(Status::Resolved);
        if d.error_codes.is_empty() {
            d.error_codes = extract_codes(cfg, &format!("{}\n{}", d.symptom, d.raw_log));
        }
        let d = d.cleaned();
        if let Err(errs) = d.validate() {
            report.failed.push(ImportIssue {
                row: row_no,
                message: errs.into_iter().map(|e| e.message).collect::<Vec<_>>().join(", "),
            });
            continue;
        }
        // 행 지문: 해석된 내용 기준 (열 순서·공백이 달라도 같은 내용이면 같은 지문)
        let key_src = format!(
            "{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
            created_at.as_deref().unwrap_or(""),
            d.equip_model,
            d.equip_unit,
            d.error_codes.join(","),
            d.symptom,
            d.raw_log,
            d.action
        );
        let import_key = format!("{:016x}", fnv1a64(key_src.as_bytes()));
        rows.push(ImportedRow { row: row_no, draft: d, created_at, author, import_key });
    }
    report.preview = rows.iter().take(5).cloned().collect();
    (rows, report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minutes() {
        assert_eq!(parse_minutes("45"), Some(45));
        assert_eq!(parse_minutes("45분"), Some(45));
        assert_eq!(parse_minutes("1시간 30분"), Some(90));
        assert_eq!(parse_minutes("1h30m"), Some(90));
        assert_eq!(parse_minutes("1:30"), Some(90));
        assert_eq!(parse_minutes("1.5h"), Some(90));
        assert_eq!(parse_minutes("90 min"), Some(90));
        assert_eq!(parse_minutes(""), None);
        assert_eq!(parse_minutes("모름"), None);
    }

    #[test]
    fn dates() {
        assert!(parse_date("2026-12-04").unwrap().starts_with("2026-12-04T00:00:00"));
        assert!(parse_date("2026/12/04 13:30").unwrap().starts_with("2026-12-04T13:30:00"));
        assert!(parse_date("2026.12.04").unwrap().starts_with("2026-12-04"));
        assert!(parse_date("2026년 12월 4일").unwrap().starts_with("2026-12-04"));
        assert!(parse_date("46360").unwrap().starts_with("2026-12-04"));
        assert_eq!(parse_date("어제"), None);
    }

    #[test]
    fn headers() {
        assert_eq!(field_for("다운타임(분)"), Some("downtime_min"));
        assert_eq!(field_for(" 조치 내용 "), Some("action"));
        assert_eq!(field_for("Error_Code"), Some("error_codes"));
        assert_eq!(field_for("비고"), None);
    }

    #[test]
    fn cp949_csv_parses() {
        let csv_text = "날짜,장비,호기,에러코드,현상,원인,조치내용,다운타임(분),상태,비고\n\
                        2026-11-02,WB-A100,3호기,E1023,본딩 압력 초과 알람,Capillary 마모,Capillary 교체 후 정상,45,완료,x\n\
                        2026-11-03,,,,,,,,,\n\
                        2026-11-04,DA-200,1,ALM-102,진공 저하,,,10,,\n";
        let (bytes, _, _) = encoding_rs::EUC_KR.encode(csv_text);
        let cfg = Config::default_config();
        let (rows, rep) = parse_csv(&bytes, &ImportOptions::default(), &cfg);
        assert_eq!(rep.encoding, "cp949");
        assert_eq!(rep.unmapped, vec!["비고"]);
        assert_eq!(rep.total_rows, 3); // 날짜만 있는 행도 행으로 셈
        assert_eq!(rows.len(), 1);
        assert_eq!(rep.failed.len(), 2); // 둘 다 조치 없음
        assert_eq!(rep.failed[0].row, 3);
        let r = &rows[0];
        assert_eq!(r.draft.equip_model, "WB-A100");
        assert_eq!(r.draft.error_codes, vec!["E1023"]);
        assert_eq!(r.draft.downtime_min, Some(45));
        assert!(r.created_at.as_deref().unwrap().starts_with("2026-11-02"));
    }

    #[test]
    fn tab_separated_and_default_model() {
        let text = "증상\t조치\n진공 알람 ALM-102\t패드 청소\n";
        let cfg = Config::default_config();
        let opts = ImportOptions { default_model: "DA-200".into(), dry_run: true };
        let (rows, rep) = parse_csv(text.as_bytes(), &opts, &cfg);
        assert_eq!(rep.delimiter, "탭");
        assert_eq!(rows[0].draft.equip_model, "DA-200");
        assert_eq!(rows[0].draft.error_codes, vec!["ALM102"]);
    }
}
