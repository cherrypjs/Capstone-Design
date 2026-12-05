//! 로컬 검색 인덱스 (%LOCALAPPDATA%\TDFix\index.sqlite).
//!
//! 공유폴더에 SQLite 를 두지 않는 이유: 네트워크 파일시스템의 잠금 구현 문제로 DB 가 깨질 수 있음
//! (https://sqlite.org/useovernet.html). 그래서 원본은 공유폴더 JSON, 인덱스는 PC마다 로컬 캐시.
//! 인덱스가 깨지면 지우고 공유폴더에서 다시 만들면 끝.
//!
//! 테이블
//! - cases       : 케이스 요약 + 원본 JSON + 정규화 결과
//! - case_codes  : 에러코드 정확 일치용
//! - case_lines  : 정규화된 로그 줄 (같은 줄을 가진 케이스 찾기)
//! - cases_fts   : FTS5 trigram 전문검색 (한글·영문·코드 섞인 텍스트 부분일치)
//! - files, dirs : 동기화용 수정시각·크기 기록
//! - helpful     : 도움됨 기록
//! - meta        : 스키마 버전, 공유폴더 경로, 설정 지문

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{params, params_from_iter, Connection, OptionalExtension, TransactionBehavior};
use serde::Serialize;
use tdfix_core::extract::extract_codes;
use tdfix_core::normalize::normalize_lines;
use tdfix_core::{canonical_code, equip_key, Case, Config, DEFAULT_PATTERNS_TOML};

use crate::error::{Result, StoreError};
use crate::share::FileStamp;

/// 스키마가 바뀌면 올림 → 기존 인덱스는 지우고 다시 만듦
pub const SCHEMA_VERSION: &str = "2";

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS cases(
  rid INTEGER PRIMARY KEY,
  id TEXT NOT NULL UNIQUE,
  rel_path TEXT NOT NULL,
  rev INTEGER NOT NULL,
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  equip_model TEXT NOT NULL,
  equip_unit TEXT NOT NULL,
  process TEXT NOT NULL,
  model_key TEXT NOT NULL,
  unit_key TEXT NOT NULL,
  status TEXT NOT NULL,
  deleted INTEGER NOT NULL,
  import_key TEXT,
  codes TEXT NOT NULL,
  norm_lines TEXT NOT NULL,
  json TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS cases_model ON cases(model_key);
CREATE INDEX IF NOT EXISTS cases_updated ON cases(updated_at);
CREATE INDEX IF NOT EXISTS cases_path ON cases(rel_path);
CREATE INDEX IF NOT EXISTS cases_import ON cases(import_key);
CREATE TABLE IF NOT EXISTS case_codes(code TEXT NOT NULL, case_rowid INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS case_codes_code ON case_codes(code);
CREATE INDEX IF NOT EXISTS case_codes_case ON case_codes(case_rowid);
CREATE TABLE IF NOT EXISTS case_lines(line_hash INTEGER NOT NULL, case_rowid INTEGER NOT NULL);
CREATE INDEX IF NOT EXISTS case_lines_line ON case_lines(line_hash);
CREATE INDEX IF NOT EXISTS case_lines_case ON case_lines(case_rowid);
CREATE VIRTUAL TABLE IF NOT EXISTS cases_fts USING fts5(
  equip, codes, symptom, cause, action, extra, raw_log,
  tokenize = 'trigram'
);
CREATE TABLE IF NOT EXISTS files(rel_path TEXT PRIMARY KEY, kind TEXT NOT NULL, mtime INTEGER NOT NULL, size INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS dirs(rel_path TEXT PRIMARY KEY, mtime INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS helpful(case_id TEXT NOT NULL, user TEXT NOT NULL, day TEXT NOT NULL, PRIMARY KEY(case_id, user, day));
"#;

/// 전문검색 열별 가중치 (equip, codes, symptom, cause, action, extra, raw_log)
const BM25_WEIGHTS: &str = "1.0, 2.0, 3.0, 2.0, 2.0, 1.0, 1.0";

/// 인덱스에서 읽은 케이스 1건 + 점수 계산에 필요한 특징
#[derive(Debug, Clone)]
pub struct IndexedRow {
    pub rid: i64,
    pub case: Case,
    pub codes: Vec<String>,
    pub lines: HashSet<String>,
    pub model_key: String,
    pub unit_key: String,
    pub helpful: u32,
}

/// 입력 화면 드롭다운용 최근 값
#[derive(Debug, Clone, Default, Serialize)]
pub struct RecentValues {
    pub models: Vec<String>,
    pub units: Vec<String>,
    pub processes: Vec<String>,
}

pub struct Index {
    conn: Connection,
    pub cfg: Config,
    path: PathBuf,
}

impl Index {
    /// 인덱스 열기. 깨졌거나 스키마·공유폴더가 다르면 새로 만듦.
    /// `given` 이 없으면 (공유폴더 접근 불가·설정 오류) 인덱스에 저장된 마지막 설정, 그것도 없으면 기본값.
    pub fn open(path: &Path, share_root: &str, given: Option<(Config, String)>) -> Result<Index> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StoreError::io(dir, e))?;
        }
        let conn = match try_open(path, share_root) {
            Ok(c) => c,
            Err(_) => {
                // 손상 등 → 파일 지우고 다시
                remove_db_files(path);
                try_open(path, share_root)?
            }
        };
        let (cfg, text) = match given {
            Some(g) => g,
            None => meta_get(&conn, "config_text")?
                .and_then(|t| Config::from_toml(&t).ok().map(|c| (c, t)))
                .unwrap_or_else(|| (Config::default_config(), DEFAULT_PATTERNS_TOML.to_string())),
        };
        let mut idx = Index { conn, cfg: cfg.clone(), path: path.to_path_buf() };
        idx.apply_config(cfg, &text)?;
        Ok(idx)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// 설정이 바뀌었으면 저장해 둔 JSON 으로 코드·정규화 결과를 다시 계산 (공유폴더 안 읽음)
    pub fn apply_config(&mut self, cfg: Config, text: &str) -> Result<bool> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let cur = meta_get(&tx, "config_fp")?;
        let changed = cur.as_deref() != Some(cfg.fingerprint.as_str());
        if changed {
            meta_set(&tx, "config_fp", &cfg.fingerprint)?;
            meta_set(&tx, "config_text", text)?;
            reindex_all(&tx, &cfg)?;
        }
        tx.commit()?;
        self.cfg = cfg;
        Ok(changed)
    }

    /// 다른 연결(백그라운드 동기화)이 설정을 바꿨으면 따라감
    pub fn refresh_config(&mut self) -> Result<()> {
        let fp = meta_get(&self.conn, "config_fp")?;
        if fp.as_deref() != Some(self.cfg.fingerprint.as_str()) {
            if let Some(text) = meta_get(&self.conn, "config_text")? {
                if let Ok(cfg) = Config::from_toml(&text) {
                    self.cfg = cfg;
                }
            }
        }
        Ok(())
    }

    /// 인덱스 내용 전부 비우기 (재생성 전). 다른 연결이 열려 있어도 안전하게 DELETE 로.
    pub fn clear_all(&mut self) -> Result<()> {
        let tx = self.conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "DELETE FROM cases; DELETE FROM case_codes; DELETE FROM case_lines; DELETE FROM cases_fts;
             DELETE FROM files; DELETE FROM dirs; DELETE FROM helpful;",
        )?;
        tx.commit()?;
        Ok(())
    }

    // ───────────── 조회 ─────────────

    pub fn counts(&self) -> Result<(i64, i64)> {
        let active: i64 = self.conn.query_row("SELECT COUNT(*) FROM cases WHERE deleted=0", [], |r| r.get(0))?;
        let deleted: i64 = self.conn.query_row("SELECT COUNT(*) FROM cases WHERE deleted=1", [], |r| r.get(0))?;
        Ok((active, deleted))
    }

    pub fn rel_path_of(&self, id: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT rel_path FROM cases WHERE id=?1", [id], |r| r.get(0))
            .optional()?)
    }

    /// 인덱스에 저장된 사본 (공유폴더에 접근 못 할 때 보여주기용)
    pub fn cached_case(&self, id: &str) -> Result<Option<Case>> {
        let json: Option<String> =
            self.conn.query_row("SELECT json FROM cases WHERE id=?1", [id], |r| r.get(0)).optional()?;
        Ok(json.and_then(|j| Case::from_json(&j).ok()))
    }

    pub fn helpful_count(&self, id: &str) -> Result<u32> {
        let n: i64 = self.conn.query_row("SELECT COUNT(*) FROM helpful WHERE case_id=?1", [id], |r| r.get(0))?;
        Ok(n as u32)
    }

    pub fn import_key_exists(&self, key: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row("SELECT 1 FROM cases WHERE import_key=?1 LIMIT 1", [key], |_| Ok(()))
            .optional()?
            .is_some())
    }

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        meta_get(&self.conn, key)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        meta_set(&self.conn, key, value)
    }

    /// 에러코드 정확 일치 후보
    pub fn code_candidates(&self, codes: &[String], model_key: Option<&str>) -> Result<Vec<i64>> {
        if codes.is_empty() {
            return Ok(Vec::new());
        }
        let ph = placeholders(codes.len());
        let mut sql = format!(
            "SELECT DISTINCT k.case_rowid FROM case_codes k JOIN cases c ON c.rid=k.case_rowid
             WHERE c.deleted=0 AND k.code IN ({ph})"
        );
        let mut args: Vec<String> = codes.to_vec();
        if let Some(m) = model_key {
            sql.push_str(&format!(" AND c.model_key=?{}", args.len() + 1));
            args.push(m.to_string());
        }
        sql.push_str(" LIMIT 2000");
        let mut st = self.conn.prepare_cached(&sql)?;
        let rows = st.query_map(params_from_iter(args.iter()), |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<Vec<i64>, _>>()?)
    }

    /// 같은 정규화 로그 줄을 가진 후보 (겹치는 줄이 많은 순). 줄은 해시로 비교.
    pub fn line_candidates(&self, lines: &[String], model_key: Option<&str>, limit: usize) -> Result<Vec<i64>> {
        if lines.is_empty() {
            return Ok(Vec::new());
        }
        let hashes: Vec<i64> = lines.iter().take(500).map(|l| line_hash(l)).collect();
        let ph = placeholders(hashes.len());
        let mut args: Vec<rusqlite::types::Value> = hashes.into_iter().map(rusqlite::types::Value::Integer).collect();
        let mut sql = format!(
            "SELECT l.case_rowid, COUNT(*) AS n FROM case_lines l JOIN cases c ON c.rid=l.case_rowid
             WHERE c.deleted=0 AND l.line_hash IN ({ph})"
        );
        if let Some(m) = model_key {
            sql.push_str(&format!(" AND c.model_key=?{}", args.len() + 1));
            args.push(rusqlite::types::Value::Text(m.to_string()));
        }
        sql.push_str(&format!(" GROUP BY l.case_rowid ORDER BY n DESC LIMIT {}", limit));
        let mut st = self.conn.prepare(&sql)?;
        let rows = st.query_map(params_from_iter(args.iter()), |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<Vec<i64>, _>>()?)
    }

    /// 전문검색 후보와 bm25 (작을수록 좋음)
    pub fn fts_candidates(&self, match_expr: &str, model_key: Option<&str>, limit: usize) -> Result<Vec<(i64, f64)>> {
        let mut sql = format!(
            "SELECT cases_fts.rowid, bm25(cases_fts, {BM25_WEIGHTS}) AS s
             FROM cases_fts JOIN cases c ON c.rid = cases_fts.rowid
             WHERE cases_fts MATCH ?1 AND c.deleted=0"
        );
        let mut args: Vec<String> = vec![match_expr.to_string()];
        if let Some(m) = model_key {
            sql.push_str(" AND c.model_key=?2");
            args.push(m.to_string());
        }
        sql.push_str(&format!(" ORDER BY s LIMIT {}", limit));
        let mut st = self.conn.prepare_cached(&sql)?;
        let rows = st.query_map(params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<std::result::Result<Vec<(i64, f64)>, _>>()?)
    }

    /// 2글자 이하 검색어 LIKE 보조 후보. 전문검색 테이블에 이미 있는 본문을 훑음 (사본을 따로 안 둠).
    /// SQLite LIKE 는 영문 대소문자를 구분하지 않음.
    pub fn like_candidates(&self, term: &str, model_key: Option<&str>, limit: usize) -> Result<Vec<i64>> {
        let pattern = format!("%{}%", escape_like(term));
        let cols = ["equip", "codes", "symptom", "cause", "action", "extra", "raw_log"];
        let cond = cols.iter().map(|c| format!("f.{c} LIKE ?1 ESCAPE '\\'")).collect::<Vec<_>>().join(" OR ");
        let mut sql = format!(
            "SELECT f.rowid FROM cases_fts f JOIN cases c ON c.rid=f.rowid WHERE c.deleted=0 AND ({cond})"
        );
        let mut args = vec![pattern];
        if let Some(m) = model_key {
            sql.push_str(" AND c.model_key=?2");
            args.push(m.to_string());
        }
        sql.push_str(&format!(" ORDER BY c.updated_at DESC LIMIT {}", limit));
        let mut st = self.conn.prepare_cached(&sql)?;
        let rows = st.query_map(params_from_iter(args.iter()), |r| r.get(0))?;
        Ok(rows.collect::<std::result::Result<Vec<i64>, _>>()?)
    }

    /// 최근 수정된 케이스 (검색어가 없을 때)
    pub fn recent(&self, model_key: Option<&str>, limit: usize) -> Result<Vec<i64>> {
        let mut st;
        let rows: Vec<i64> = if let Some(m) = model_key {
            st = self.conn.prepare_cached(
                "SELECT rid FROM cases WHERE deleted=0 AND model_key=?1 ORDER BY updated_at DESC, id DESC LIMIT ?2",
            )?;
            let it = st.query_map(params![m, limit as i64], |r| r.get(0))?;
            it.collect::<std::result::Result<_, _>>()?
        } else {
            st = self
                .conn
                .prepare_cached("SELECT rid FROM cases WHERE deleted=0 ORDER BY updated_at DESC, id DESC LIMIT ?1")?;
            let it = st.query_map(params![limit as i64], |r| r.get(0))?;
            it.collect::<std::result::Result<_, _>>()?
        };
        Ok(rows)
    }

    /// 후보들의 상세 + 특징 읽기. 돌려주는 순서는 `rids` 순서 그대로 (최근 목록이 이 순서에 기댐).
    pub fn load_rows(&self, rids: &[i64]) -> Result<Vec<IndexedRow>> {
        let mut out = Vec::with_capacity(rids.len());
        for chunk in rids.chunks(500) {
            let ph = placeholders(chunk.len());
            let sql = format!(
                "SELECT c.rid, c.json, c.codes, c.norm_lines, c.model_key, c.unit_key,
                        (SELECT COUNT(*) FROM helpful h WHERE h.case_id = c.id)
                 FROM cases c WHERE c.rid IN ({ph})"
            );
            let mut st = self.conn.prepare(&sql)?;
            let rows = st.query_map(params_from_iter(chunk.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })?;
            for row in rows {
                let (rid, json, codes, lines, model_key, unit_key, helpful) = row?;
                let Ok(case) = Case::from_json(&json) else { continue };
                out.push(IndexedRow {
                    rid,
                    case,
                    codes: codes.split(' ').filter(|s| !s.is_empty()).map(String::from).collect(),
                    lines: lines.split('\n').filter(|s| !s.is_empty()).map(String::from).collect(),
                    model_key,
                    unit_key,
                    helpful: helpful as u32,
                });
            }
        }
        // SQL 의 IN (...) 은 순서를 보장하지 않으므로 요청 순서로 되돌림
        let pos: std::collections::HashMap<i64, usize> = rids.iter().enumerate().map(|(i, r)| (*r, i)).collect();
        out.sort_by_key(|r| pos.get(&r.rid).copied().unwrap_or(usize::MAX));
        Ok(out)
    }

    pub fn recent_values(&self) -> Result<RecentValues> {
        let collect = |sql: &str| -> Result<Vec<String>> {
            let mut st = self.conn.prepare(sql)?;
            let rows = st.query_map([], |r| r.get::<_, String>(0))?;
            Ok(rows.filter_map(|r| r.ok()).filter(|s| !s.trim().is_empty()).collect())
        };
        Ok(RecentValues {
            models: collect(
                "SELECT equip_model FROM cases WHERE deleted=0 AND equip_model<>''
                 GROUP BY model_key ORDER BY MAX(updated_at) DESC LIMIT 50",
            )?,
            units: collect(
                "SELECT equip_unit FROM cases WHERE deleted=0 AND equip_unit<>''
                 GROUP BY unit_key ORDER BY COUNT(*) DESC LIMIT 50",
            )?,
            processes: collect(
                "SELECT process FROM cases WHERE deleted=0 AND process<>''
                 GROUP BY process ORDER BY COUNT(*) DESC LIMIT 30",
            )?,
        })
    }

    // ───────────── 동기화용 ─────────────

    pub fn file_stamps(&self, kind: &str) -> Result<HashMap<String, FileStamp>> {
        let mut st = self.conn.prepare("SELECT rel_path, mtime, size FROM files WHERE kind=?1")?;
        let rows = st.query_map([kind], |r| {
            Ok((r.get::<_, String>(0)?, FileStamp { mtime: r.get(1)?, size: r.get(2)? }))
        })?;
        Ok(rows.collect::<std::result::Result<HashMap<_, _>, _>>()?)
    }

    pub fn dir_stamps(&self) -> Result<HashMap<String, i64>> {
        let mut st = self.conn.prepare("SELECT rel_path, mtime FROM dirs")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(rows.collect::<std::result::Result<HashMap<_, _>, _>>()?)
    }
}

// ───────────── 쓰기 (트랜잭션 안에서도 쓰도록 &Connection 받는 함수) ─────────────

/// 케이스 1건 반영 (있으면 갱신). 삭제 표시된 케이스는 검색 대상에서 뺌.
pub fn upsert_case(conn: &Connection, cfg: &Config, case: &Case, rel: &str) -> Result<()> {
    let json = serde_json::to_string(case).map_err(|e| StoreError::Other(e.to_string()))?;
    let existing: Option<i64> =
        conn.query_row("SELECT rid FROM cases WHERE id=?1", [&case.id], |r| r.get(0)).optional()?;
    let rid = match existing {
        Some(rid) => {
            conn.execute(
                "UPDATE cases SET rel_path=?2, rev=?3, created_at=?4, updated_at=?5, equip_model=?6, equip_unit=?7,
                 process=?8, model_key=?9, unit_key=?10, status=?11, deleted=?12, import_key=?13, json=?14
                 WHERE rid=?1",
                params![
                    rid,
                    rel,
                    case.rev,
                    case.created_at,
                    case.updated_at,
                    case.equip_model,
                    case.equip_unit,
                    case.process,
                    equip_key(&case.equip_model),
                    equip_key(&case.equip_unit),
                    case.status.as_str(),
                    case.deleted as i64,
                    case.import_key,
                    json
                ],
            )?;
            rid
        }
        None => {
            conn.execute(
                "INSERT INTO cases(id, rel_path, rev, created_at, updated_at, equip_model, equip_unit, process,
                 model_key, unit_key, status, deleted, import_key, codes, norm_lines, json)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, '', '', ?14)",
                params![
                    case.id,
                    rel,
                    case.rev,
                    case.created_at,
                    case.updated_at,
                    case.equip_model,
                    case.equip_unit,
                    case.process,
                    equip_key(&case.equip_model),
                    equip_key(&case.equip_unit),
                    case.status.as_str(),
                    case.deleted as i64,
                    case.import_key,
                    json
                ],
            )?;
            conn.last_insert_rowid()
        }
    };
    write_features(conn, cfg, rid, case)
}

/// 코드·정규화 줄·전문검색 내용 다시 쓰기
fn write_features(conn: &Connection, cfg: &Config, rid: i64, case: &Case) -> Result<()> {
    conn.execute("DELETE FROM case_codes WHERE case_rowid=?1", [rid])?;
    conn.execute("DELETE FROM case_lines WHERE case_rowid=?1", [rid])?;
    conn.execute("DELETE FROM cases_fts WHERE rowid=?1", [rid])?;

    let codes = case_codes(cfg, case);
    let lines = normalize_lines(cfg, &format!("{}\n{}", case.symptom, case.raw_log));
    conn.execute(
        "UPDATE cases SET codes=?2, norm_lines=?3 WHERE rid=?1",
        params![rid, codes.join(" "), lines.join("\n")],
    )?;
    if case.deleted {
        return Ok(());
    }
    {
        let mut st = conn.prepare_cached("INSERT INTO case_codes(code, case_rowid) VALUES(?1, ?2)")?;
        for c in &codes {
            st.execute(params![c, rid])?;
        }
    }
    {
        let mut st = conn.prepare_cached("INSERT INTO case_lines(line_hash, case_rowid) VALUES(?1, ?2)")?;
        for l in &lines {
            st.execute(params![line_hash(l), rid])?;
        }
    }
    let equip = format!("{} {}", case.equip_model, case.equip_unit);
    let extra = format!("{} {} {}", case.process, case.parts.join(" "), case.tags.join(" "));
    conn.execute(
        "INSERT INTO cases_fts(rowid, equip, codes, symptom, cause, action, extra, raw_log)
         VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        params![rid, equip, codes.join(" "), case.symptom, case.cause, case.action, extra, case.raw_log],
    )?;
    Ok(())
}

/// 케이스의 검색용 코드: 사람이 확인한 error_codes 가 있으면 그것, 없으면 본문에서 추출
pub fn case_codes(cfg: &Config, case: &Case) -> Vec<String> {
    let mut codes: Vec<String> = case.error_codes.iter().map(|c| canonical_code(c)).filter(|c| !c.is_empty()).collect();
    if codes.is_empty() {
        codes = extract_codes(cfg, &format!("{}\n{}", case.symptom, case.raw_log));
    }
    codes.dedup();
    codes
}

/// 공유폴더에서 파일이 사라진 케이스를 인덱스에서 뺌
pub fn remove_case_by_path(conn: &Connection, rel: &str) -> Result<bool> {
    let rid: Option<i64> =
        conn.query_row("SELECT rid FROM cases WHERE rel_path=?1", [rel], |r| r.get(0)).optional()?;
    if let Some(rid) = rid {
        conn.execute("DELETE FROM case_codes WHERE case_rowid=?1", [rid])?;
        conn.execute("DELETE FROM case_lines WHERE case_rowid=?1", [rid])?;
        conn.execute("DELETE FROM cases_fts WHERE rowid=?1", [rid])?;
        conn.execute("DELETE FROM cases WHERE rid=?1", [rid])?;
        Ok(true)
    } else {
        Ok(false)
    }
}

pub fn set_file(conn: &Connection, rel: &str, kind: &str, stamp: FileStamp) -> Result<()> {
    conn.execute(
        "INSERT INTO files(rel_path, kind, mtime, size) VALUES(?1, ?2, ?3, ?4)
         ON CONFLICT(rel_path) DO UPDATE SET kind=excluded.kind, mtime=excluded.mtime, size=excluded.size",
        params![rel, kind, stamp.mtime, stamp.size],
    )?;
    Ok(())
}

pub fn remove_file(conn: &Connection, rel: &str) -> Result<()> {
    conn.execute("DELETE FROM files WHERE rel_path=?1", [rel])?;
    Ok(())
}

pub fn set_dir(conn: &Connection, rel: &str, mtime: i64) -> Result<()> {
    conn.execute(
        "INSERT INTO dirs(rel_path, mtime) VALUES(?1, ?2) ON CONFLICT(rel_path) DO UPDATE SET mtime=excluded.mtime",
        params![rel, mtime],
    )?;
    Ok(())
}

pub fn remove_dir(conn: &Connection, rel: &str) -> Result<()> {
    conn.execute("DELETE FROM dirs WHERE rel_path=?1", [rel])?;
    Ok(())
}

/// 한 사용자의 도움됨 기록을 통째로 교체
pub fn replace_feedback(conn: &Connection, user: &str, records: &[(String, String)]) -> Result<()> {
    conn.execute("DELETE FROM helpful WHERE user=?1", [user])?;
    let mut st = conn.prepare_cached("INSERT OR IGNORE INTO helpful(case_id, user, day) VALUES(?1, ?2, ?3)")?;
    for (case_id, day) in records {
        st.execute(params![case_id, user, day])?;
    }
    Ok(())
}

pub fn add_helpful(conn: &Connection, case_id: &str, user: &str, day: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO helpful(case_id, user, day) VALUES(?1, ?2, ?3)",
        params![case_id, user, day],
    )?;
    Ok(())
}

fn reindex_all(conn: &Connection, cfg: &Config) -> Result<()> {
    let rows: Vec<(i64, String)> = {
        let mut st = conn.prepare("SELECT rid, json FROM cases")?;
        let it = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        it.collect::<std::result::Result<_, _>>()?
    };
    for (rid, json) in rows {
        if let Ok(case) = Case::from_json(&json) {
            write_features(conn, cfg, rid, &case)?;
        }
    }
    Ok(())
}

fn meta_get(conn: &Connection, key: &str) -> Result<Option<String>> {
    Ok(conn.query_row("SELECT value FROM meta WHERE key=?1", [key], |r| r.get(0)).optional()?)
}

fn meta_set(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
        params![key, value],
    )?;
    Ok(())
}

/// 정규화된 줄 → 64비트 해시 (case_lines 에 줄 전체 대신 저장해 인덱스 크기를 줄임)
fn line_hash(line: &str) -> i64 {
    tdfix_core::config::fnv1a64(line.as_bytes()) as i64
}

fn placeholders(n: usize) -> String {
    (1..=n).map(|i| format!("?{i}")).collect::<Vec<_>>().join(",")
}

fn escape_like(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

fn remove_db_files(path: &Path) {
    let _ = std::fs::remove_file(path);
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut p = path.as_os_str().to_owned();
        p.push(suffix);
        let _ = std::fs::remove_file(PathBuf::from(p));
    }
}

fn try_open(path: &Path, share_root: &str) -> Result<Connection> {
    let conn = open_conn(path)?;
    let check: String = conn.query_row("PRAGMA quick_check", [], |r| r.get(0))?;
    if check != "ok" {
        return Err(StoreError::Other(format!("인덱스 손상: {check}")));
    }
    let has_meta: bool = conn
        .query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='meta'", [], |_| Ok(()))
        .optional()?
        .is_some();
    let (version, root) = if has_meta {
        (meta_get(&conn, "schema_version")?, meta_get(&conn, "share_root")?)
    } else {
        (None, None)
    };
    let fresh = !has_meta;
    if !fresh && (version.as_deref() != Some(SCHEMA_VERSION) || root.as_deref() != Some(share_root)) {
        // 스키마가 바뀌었거나 다른 공유폴더 → 처음부터
        drop(conn);
        remove_db_files(path);
        let conn = open_conn(path)?;
        init_schema(&conn, share_root)?;
        return Ok(conn);
    }
    init_schema(&conn, share_root)?;
    Ok(conn)
}

fn open_conn(path: &Path) -> Result<Connection> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(Duration::from_secs(10))?;
    conn.query_row("PRAGMA journal_mode=WAL", [], |_| Ok(()))?;
    conn.execute_batch("PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY;")?;
    Ok(conn)
}

fn init_schema(conn: &Connection, share_root: &str) -> Result<()> {
    conn.execute_batch(SCHEMA)?;
    meta_set(conn, "schema_version", SCHEMA_VERSION)?;
    meta_set(conn, "share_root", share_root)?;
    Ok(())
}
