//! 공유폴더 → 로컬 인덱스 동기화.
//!
//! 폴더 감시 대신 단순 폴링: 시작 시·저장 직후·5분마다 폴더를 훑어
//! 수정시각·크기가 바뀐 파일만 다시 읽음.
//!
//! - Full : cases 아래 전부 훑음 (시작 시, 30분마다, 인덱스 재생성)
//! - Quick: 월 폴더(cases/YYYY/MM)의 수정시각이 그대로면 그 폴더는 건너뜀.
//!          새 파일·이름 변경(우리 앱의 저장 방식)은 폴더 수정시각을 바꾸므로 잡힘.
//!          메모장으로 직접 고친 파일은 다음 Full 때 반영.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::time::Instant;

use rusqlite::TransactionBehavior;
use serde::{Deserialize, Serialize};
use tdfix_core::{Case, Config};

use crate::error::{Result, StoreError};
use crate::feedback::parse_feedback;
use crate::index::{self, Index};
use crate::share::{FileStamp, Share, CASES_DIR, FEEDBACK_DIR};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SyncMode {
    Full,
    Quick,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SyncIssue {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncReport {
    pub mode: String,
    pub dirs_scanned: usize,
    pub dirs_skipped: usize,
    pub files_seen: usize,
    pub added: usize,
    pub updated: usize,
    pub removed: usize,
    pub feedback_files: usize,
    pub config_reloaded: bool,
    pub issues: Vec<SyncIssue>,
    pub took_ms: u64,
    pub finished_at: String,
}

impl SyncReport {
    pub fn changed(&self) -> bool {
        self.added + self.updated + self.removed + self.feedback_files > 0 || self.config_reloaded
    }
}

pub fn sync(share: &Share, index: &mut Index, mode: SyncMode) -> Result<SyncReport> {
    let t0 = Instant::now();
    let mut rep = SyncReport {
        mode: match mode {
            SyncMode::Full => "full".into(),
            SyncMode::Quick => "quick".into(),
        },
        ..Default::default()
    };
    if !share.root().is_dir() {
        return Err(StoreError::io(
            share.root(),
            std::io::Error::new(std::io::ErrorKind::NotFound, "공유폴더에 접근할 수 없습니다"),
        ));
    }
    sync_config(share, index, &mut rep)?;
    sync_cases(share, index, mode, &mut rep)?;
    sync_feedback(share, index, &mut rep)?;
    rep.took_ms = t0.elapsed().as_millis() as u64;
    rep.finished_at = crate::now_string();
    index.set_meta("last_sync", &rep.finished_at)?;
    if mode == SyncMode::Full {
        index.set_meta("last_full_sync", &rep.finished_at)?;
    }
    Ok(rep)
}

/// config/patterns.toml 이 바뀌었으면 다시 읽고, 정규화 결과가 달라지면 인덱스 재계산
fn sync_config(share: &Share, index: &mut Index, rep: &mut SyncReport) -> Result<()> {
    match share.read_config() {
        Ok(Some((text, _stamp))) => {
            let fp = tdfix_core::config::fingerprint(&text);
            if fp != index.cfg.fingerprint {
                match Config::from_toml(&text) {
                    Ok(cfg) => {
                        rep.config_reloaded = index.apply_config(cfg, &text)?;
                        index.set_meta("config_error", "")?;
                    }
                    Err(e) => {
                        let msg = e.to_string();
                        if index.meta("config_error")?.as_deref() != Some(msg.as_str()) {
                            index.set_meta("config_error", &msg)?;
                        }
                        rep.issues.push(SyncIssue { path: crate::share::PATTERNS_FILE.into(), message: msg });
                    }
                }
            } else {
                index.set_meta("config_error", "")?;
            }
        }
        Ok(None) => {}
        Err(e) => rep.issues.push(SyncIssue { path: crate::share::PATTERNS_FILE.into(), message: e.to_string() }),
    }
    Ok(())
}

struct Walk<'a> {
    mode: SyncMode,
    known: &'a HashMap<String, FileStamp>,
    known_dirs: &'a HashMap<String, i64>,
    seen: HashSet<String>,
    /// 목록을 읽은 폴더 안에서 본 하위 폴더 (건너뛴 월 폴더 포함)
    seen_dirs: HashSet<String>,
    listed_dirs: HashSet<String>,
    to_read: Vec<(String, FileStamp)>,
    dir_stamps: Vec<(String, i64)>,
}

fn dir_mtime(path: &Path) -> Option<i64> {
    fs::metadata(path).ok().map(|m| FileStamp::of(&m).mtime)
}

fn walk_dir(w: &mut Walk, abs: &Path, rel: &str, depth: usize, rep: &mut SyncReport) {
    let entries = match fs::read_dir(abs) {
        Ok(e) => e,
        Err(e) => {
            rep.issues.push(SyncIssue { path: rel.to_string(), message: e.to_string() });
            return;
        }
    };
    rep.dirs_scanned += 1;
    let mut subdirs: Vec<(std::path::PathBuf, String)> = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let Ok(ft) = entry.file_type() else { continue };
        let child_rel = format!("{}/{}", rel, name);
        if ft.is_dir() {
            w.seen_dirs.insert(child_rel.clone());
            subdirs.push((entry.path(), child_rel));
        } else if name.ends_with(".json") {
            let Ok(meta) = entry.metadata() else { continue };
            let stamp = FileStamp::of(&meta);
            rep.files_seen += 1;
            if w.known.get(&child_rel) != Some(&stamp) {
                w.to_read.push((child_rel.clone(), stamp));
            }
            w.seen.insert(child_rel);
        }
    }
    w.listed_dirs.insert(rel.to_string());
    for (path, child_rel) in subdirs {
        // 월 폴더(cases/YYYY/MM)는 수정시각으로 건너뛰기 판단. 목록 읽기 전에 시각을 먼저 잼.
        if depth + 1 == 2 {
            if let Some(m) = dir_mtime(&path) {
                if w.mode == SyncMode::Quick && w.known_dirs.get(&child_rel) == Some(&m) {
                    rep.dirs_skipped += 1;
                    continue;
                }
                w.dir_stamps.push((child_rel.clone(), m));
            }
        }
        walk_dir(w, &path, &child_rel, depth + 1, rep);
    }
}

/// 인덱스가 아는 경로(cases/2026/03/x.json)가 공유폴더에서 사라졌는지.
/// 위 폴더부터 내려가며, 목록을 읽은 폴더에 다음 단계가 없으면 사라진 것. 목록을 못 읽은(또는 건너뛴) 폴더를 만나면 모름 → 유지.
fn is_gone(w: &Walk, rel: &str, is_dir: bool) -> bool {
    let parts: Vec<&str> = rel.split('/').collect();
    for i in 1..parts.len() {
        if !w.listed_dirs.contains(&parts[..i].join("/")) {
            return false;
        }
        let child = parts[..=i].join("/");
        let last = i == parts.len() - 1;
        let present = if last && !is_dir { w.seen.contains(&child) } else { w.seen_dirs.contains(&child) };
        if !present {
            return true;
        }
    }
    false
}

fn sync_cases(share: &Share, index: &mut Index, mode: SyncMode, rep: &mut SyncReport) -> Result<()> {
    let known = index.file_stamps("case")?;
    let known_dirs = index.dir_stamps()?;
    let mut w = Walk {
        mode,
        known: &known,
        known_dirs: &known_dirs,
        seen: HashSet::new(),
        seen_dirs: HashSet::new(),
        listed_dirs: HashSet::new(),
        to_read: Vec::new(),
        dir_stamps: Vec::new(),
    };
    let root = share.abs(CASES_DIR);
    // cases 폴더 자체가 없으면(공유폴더는 보이는데) 케이스가 전부 지워진 것. 네트워크 오류와 구분하려고 공유폴더를 다시 확인.
    let root_gone = matches!(fs::metadata(&root), Err(e) if e.kind() == std::io::ErrorKind::NotFound) && share.root().is_dir();
    if !root_gone {
        walk_dir(&mut w, &root, CASES_DIR, 0, rep);
    }

    // 파일 읽기는 트랜잭션 밖에서 (네트워크가 느려도 인덱스를 오래 잡지 않게)
    let mut loaded: Vec<(String, FileStamp, Option<Case>)> = Vec::new();
    for (rel, stamp) in &w.to_read {
        match share.read_case(rel) {
            Ok((case, real)) => loaded.push((rel.clone(), real, Some(case))),
            Err(StoreError::BadFile { path, message }) => {
                // 형식이 깨진 파일은 기록만 해 두고 다시 바뀔 때까지 건너뜀 (이전에 읽은 내용은 유지)
                rep.issues.push(SyncIssue { path, message });
                loaded.push((rel.clone(), *stamp, None));
            }
            Err(e) => rep.issues.push(SyncIssue { path: rel.clone(), message: e.to_string() }),
        }
    }

    // 사라진 파일·폴더. 목록을 못 읽은 폴더 아래는 판단하지 않음 (네트워크 오류로 인덱스를 지우지 않게)
    let removed: Vec<&String> = known.keys().filter(|rel| root_gone || is_gone(&w, rel, false)).collect();
    let removed_dirs: Vec<&String> = known_dirs.keys().filter(|rel| root_gone || is_gone(&w, rel, true)).collect();

    let cfg = index.cfg.clone();
    let tx = index.conn_mut().transaction_with_behavior(TransactionBehavior::Immediate)?;
    for rel in &removed {
        if index::remove_case_by_path(&tx, rel)? {
            rep.removed += 1;
        }
        index::remove_file(&tx, rel)?;
    }
    for (rel, stamp, case) in &loaded {
        if let Some(case) = case {
            index::upsert_case(&tx, &cfg, case, rel)?;
            if known.contains_key(rel) {
                rep.updated += 1;
            } else {
                rep.added += 1;
            }
        }
        index::set_file(&tx, rel, "case", *stamp)?;
    }
    for rel in &removed_dirs {
        index::remove_dir(&tx, rel)?;
    }
    for (rel, m) in &w.dir_stamps {
        index::set_dir(&tx, rel, *m)?;
    }
    tx.commit()?;
    Ok(())
}

fn sync_feedback(share: &Share, index: &mut Index, rep: &mut SyncReport) -> Result<()> {
    let dir = share.abs(FEEDBACK_DIR);
    let known = index.file_stamps("feedback")?;
    let mut seen: HashSet<String> = HashSet::new();
    let mut changed: Vec<(String, String, FileStamp, Vec<(String, String)>)> = Vec::new();
    let entries = match fs::read_dir(&dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            rep.issues.push(SyncIssue { path: FEEDBACK_DIR.into(), message: e.to_string() });
            return Ok(());
        }
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(user) = name.strip_suffix(".jsonl") else { continue };
        let Ok(meta) = entry.metadata() else { continue };
        let rel = format!("{}/{}", FEEDBACK_DIR, name);
        let stamp = FileStamp::of(&meta);
        seen.insert(rel.clone());
        if known.get(&rel) == Some(&stamp) {
            continue;
        }
        match fs::read(entry.path()) {
            Ok(bytes) => {
                let recs = parse_feedback(&String::from_utf8_lossy(&bytes));
                let pairs = recs.into_iter().map(|r| { let day = r.day(); (r.case_id, day) }).collect();
                changed.push((rel, user.to_string(), stamp, pairs));
            }
            Err(e) => rep.issues.push(SyncIssue { path: rel, message: e.to_string() }),
        }
    }
    let tx = index.conn_mut().transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (rel, user, stamp, pairs) in &changed {
        index::replace_feedback(&tx, user, pairs)?;
        index::set_file(&tx, rel, "feedback", *stamp)?;
        rep.feedback_files += 1;
    }
    for rel in known.keys().filter(|r| !seen.contains(*r)) {
        if let Some(user) = rel.strip_prefix("feedback/").and_then(|n| n.strip_suffix(".jsonl")) {
            index::replace_feedback(&tx, user, &[])?;
        }
        index::remove_file(&tx, rel)?;
        rep.feedback_files += 1;
    }
    tx.commit()?;
    Ok(())
}
