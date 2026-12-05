//! 저장소 통합 테스트: 공유폴더 1개 + PC 2대(각자 로컬 인덱스) 흉내.

use std::path::Path;

use tdfix_core::{CaseDraft, Status};
use tdfix_store::{ImportOptions, SearchQuery, Store, StoreError, SyncMode};

fn draft(model: &str, code: &str, symptom: &str, log: &str, action: &str) -> CaseDraft {
    CaseDraft {
        equip_model: model.into(),
        error_codes: if code.is_empty() { vec![] } else { vec![code.into()] },
        symptom: symptom.into(),
        raw_log: log.into(),
        action: action.into(),
        downtime_min: Some(30),
        ..Default::default()
    }
}

fn pc(share: &Path, local: &Path, name: &str, user: &str) -> Store {
    Store::open(share, &local.join(format!("{name}.sqlite")), user).unwrap()
}

fn q(text: &str) -> SearchQuery {
    SearchQuery { text: text.into(), ..Default::default() }
}

#[test]
fn register_then_search_finds_it_first() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut s = pc(share.path(), local.path(), "a", "박준서");
    s.create(&draft("WB-A100", "", "진공 센서 이상", "vacuum sensor fail", "센서 커넥터 재체결")).unwrap();
    let target = s
        .create(&draft(
            "WB-A100",
            "E1023",
            "본딩 후 알람 연속 발생",
            "2026-11-30 08:15:42 [ERR] E1023 Bond force over limit: 149.0g (LOT CD99881)\n2026-11-30 08:15:43 [INF] Bond head stop",
            "Capillary 교체",
        ))
        .unwrap();
    assert_eq!(target.rev, 1);
    assert!(share.path().join(target.rel_path()).exists());

    let r = s
        .search(&q("2026-12-04 13:02:11 [ERR] E1023 Bond force over limit: 152.3g (LOT AB12345)"))
        .unwrap();
    assert_eq!(r.mode, "search");
    assert_eq!(r.codes, vec!["E1023"]);
    let top = &r.hits[0];
    assert_eq!(top.id, target.id);
    assert_eq!(top.matched_codes, vec!["E1023"]);
    assert_eq!(top.matched_line_count, 1);
    assert!(top.reasons.iter().any(|x| x.contains("E1023")));
    assert!(top.score.total >= 60.0, "{:?}", top.score);

    // 2글자 한글 검색어는 LIKE 로 보조
    let r = s.search(&q("진공")).unwrap();
    assert_eq!(r.hits.len(), 1);
    assert_eq!(r.hits[0].symptom, "진공 센서 이상");
    // 띄어쓴 구절
    let r = s.search(&q("진공 센서")).unwrap();
    assert_eq!(r.hits[0].symptom, "진공 센서 이상");

    // 검색어 없으면 최근순
    let r = s.search(&q("")).unwrap();
    assert_eq!(r.mode, "recent");
    assert_eq!(r.hits.len(), 2);
}

#[test]
fn two_pcs_save_concurrently_without_conflict() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut handles = Vec::new();
    for (name, user) in [("pc1", "김철수"), ("pc2", "이영희")] {
        let share = share.path().to_path_buf();
        let local = local.path().to_path_buf();
        handles.push(std::thread::spawn(move || {
            let mut s = pc(&share, &local, name, user);
            for i in 0..60 {
                s.create(&draft("DA-200", "ALM-102", &format!("{user} 진공 저하 {i}"), "", "패드 청소")).unwrap();
            }
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    // 각 PC가 전체 동기화하면 120건 모두 보임
    let mut a = pc(share.path(), local.path(), "pc1", "김철수");
    let mut b = pc(share.path(), local.path(), "pc2", "이영희");
    let ra = a.sync(SyncMode::Full).unwrap();
    let rb = b.sync(SyncMode::Full).unwrap();
    assert!(ra.issues.is_empty() && rb.issues.is_empty(), "{:?} {:?}", ra.issues, rb.issues);
    assert_eq!(a.status().unwrap().cases, 120);
    assert_eq!(b.status().unwrap().cases, 120);
    assert_eq!(ra.added, 60); // 자기가 쓴 60건은 이미 인덱스에 있음
    // .tmp 찌꺼기 없음
    let tmp = walk_count(share.path(), ".tmp");
    assert_eq!(tmp, 0);
}

fn walk_count(dir: &Path, suffix: &str) -> usize {
    let mut n = 0;
    for e in std::fs::read_dir(dir).unwrap().flatten() {
        let p = e.path();
        if p.is_dir() {
            n += walk_count(&p, suffix);
        } else if p.to_string_lossy().ends_with(suffix) {
            n += 1;
        }
    }
    n
}

#[test]
fn edit_conflict_is_detected_and_resolvable() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut a = pc(share.path(), local.path(), "a", "김철수");
    let mut b = pc(share.path(), local.path(), "b", "이영희");
    let c = a.create(&draft("SAW-3", "ERR52", "블레이드 파손", "", "블레이드 교체")).unwrap();
    b.sync(SyncMode::Quick).unwrap();

    // 둘 다 rev 1 을 열고 수정
    let mut da = c.draft();
    da.cause = "블레이드 수명 초과".into();
    let mut db = c.draft();
    db.cause = "냉각수 부족".into();
    let saved = a.update(&c.id, 1, &da).unwrap();
    assert_eq!(saved.rev, 2);
    match b.update(&c.id, 1, &db) {
        Err(StoreError::Conflict { base, current }) => {
            assert_eq!(base, 1);
            assert_eq!(current.rev, 2);
            assert_eq!(current.cause, "블레이드 수명 초과");
            // 비교 후 덮어쓰기 = 최신 rev 기준으로 다시 저장
            let merged = b.update(&c.id, current.rev, &db).unwrap();
            assert_eq!(merged.rev, 3);
            assert_eq!(merged.updated_by, "이영희");
            assert_eq!(merged.author, "김철수");
        }
        other => panic!("충돌이어야 함: {other:?}"),
    }
}

#[test]
fn quick_sync_sees_new_edited_and_deleted_cases() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut a = pc(share.path(), local.path(), "a", "김철수");
    let mut b = pc(share.path(), local.path(), "b", "이영희");
    b.sync(SyncMode::Full).unwrap();

    let c = a.create(&draft("MD-50", "E2001", "금형 온도 이상", "", "히터 교체")).unwrap();
    let r = b.sync(SyncMode::Quick).unwrap();
    assert_eq!(r.added, 1, "{r:?}");
    assert_eq!(b.search(&q("E2001")).unwrap().hits.len(), 1);

    // 수정 (.tmp → 이름 변경이라 폴더 수정시각이 바뀜)
    std::thread::sleep(std::time::Duration::from_millis(20));
    let mut d = c.draft();
    d.action = "히터·열전대 교체".into();
    a.update(&c.id, 1, &d).unwrap();
    let r = b.sync(SyncMode::Quick).unwrap();
    assert_eq!(r.updated, 1, "{r:?}");
    assert_eq!(b.search(&q("E2001")).unwrap().hits[0].action, "히터·열전대 교체");

    // 아무것도 안 바뀌면 월 폴더를 건너뜀
    let r = b.sync(SyncMode::Quick).unwrap();
    assert_eq!(r.dirs_skipped, 1);
    assert!(!r.changed());

    // 삭제 표시 → 검색에서 빠짐
    a.set_deleted(&c.id, 2, true).unwrap();
    b.sync(SyncMode::Quick).unwrap();
    assert!(b.search(&q("E2001")).unwrap().hits.is_empty());
    assert_eq!(b.status().unwrap().deleted, 1);

    // 파일을 직접 지우면 인덱스에서도 사라짐
    std::fs::remove_file(share.path().join(c.rel_path())).unwrap();
    let r = b.sync(SyncMode::Full).unwrap();
    assert_eq!(r.removed, 1);
    assert_eq!(b.status().unwrap().deleted, 0);
}

#[test]
fn helpful_votes_are_shared_and_raise_rank() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut a = pc(share.path(), local.path(), "a", "김철수");
    let mut b = pc(share.path(), local.path(), "b", "이영희");
    let c1 = a.create(&draft("TH-8", "ALM-310", "소켓 접촉 불량", "", "소켓 청소")).unwrap();
    let c2 = a.create(&draft("TH-8", "ALM-310", "소켓 접촉 불량", "", "소켓 교체")).unwrap();
    b.sync(SyncMode::Full).unwrap();
    let before = b.search(&q("ALM-310")).unwrap();
    assert_eq!(before.hits.len(), 2);

    assert_eq!(a.mark_helpful(&c1.id, &["ALM310".into()]).unwrap(), 1);
    assert_eq!(a.mark_helpful(&c1.id, &[]).unwrap(), 1); // 같은 날 같은 사람은 1번
    b.mark_helpful(&c1.id, &[]).unwrap();
    let r = b.sync(SyncMode::Quick).unwrap();
    assert_eq!(r.feedback_files, 1);
    let after = b.search(&q("ALM-310")).unwrap();
    assert_eq!(after.hits[0].id, c1.id);
    assert_eq!(after.hits[0].helpful, 2);
    assert!(after.hits[0].score.total > after.hits[1].score.total);
    let _ = c2;
}

#[test]
fn config_change_reindexes_codes() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut s = pc(share.path(), local.path(), "a", "김철수");
    s.create(&draft("X-1", "", "", "Error Code: 7788 head crash", "헤드 교체")).unwrap();
    assert!(s.search(&q("E7788")).unwrap().hits.is_empty());

    // 새 메이커 패턴 추가
    let cfg_path = share.path().join("config/patterns.toml");
    let mut text = std::fs::read_to_string(&cfg_path).unwrap();
    text.push_str("\n[[code_patterns]]\nmaker = \"X\"\nregex = 'error\\s*code\\s*[:=]?\\s*(?P<code>\\d{4})'\nprefix = \"E\"\n");
    std::fs::write(&cfg_path, text).unwrap();
    let r = s.sync(SyncMode::Quick).unwrap();
    assert!(r.config_reloaded);
    let hits = s.search(&q("E7788")).unwrap().hits;
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].matched_codes, vec!["E7788"]);

    // 깨진 설정 → 이전 설정 유지 + 오류 표시
    std::fs::write(&cfg_path, "[[code_patterns]]\nregex = '('\n").unwrap();
    let r = s.sync(SyncMode::Quick).unwrap();
    assert_eq!(r.issues.len(), 1);
    assert!(s.status().unwrap().config_error.is_some());
    assert_eq!(s.search(&q("E7788")).unwrap().hits.len(), 1);
}

#[test]
fn corrupt_index_is_rebuilt_from_share() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let idx = local.path().join("index.sqlite");
    {
        let mut s = Store::open(share.path(), &idx, "김철수").unwrap();
        s.create(&draft("WB-A100", "E1023", "본딩 알람", "", "교체")).unwrap();
    }
    std::fs::write(&idx, b"this is not a sqlite database at all, just garbage bytes......").unwrap();
    let _ = std::fs::remove_file(local.path().join("index.sqlite-wal"));
    let mut s = Store::open(share.path(), &idx, "김철수").unwrap();
    assert_eq!(s.status().unwrap().cases, 0);
    s.sync(SyncMode::Full).unwrap();
    assert_eq!(s.status().unwrap().cases, 1);
    // 명시적 재생성
    let r = s.rebuild().unwrap();
    assert_eq!(r.added, 1);
}

#[test]
fn validation_errors_block_save() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut s = pc(share.path(), local.path(), "a", "김철수");
    match s.create(&CaseDraft::default()) {
        Err(StoreError::Validation(errs)) => assert_eq!(errs.len(), 3),
        other => panic!("{other:?}"),
    }
}

#[test]
fn csv_import_is_idempotent() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut s = pc(share.path(), local.path(), "a", "박준서");
    let csv = "날짜,장비,에러코드,증상,조치,다운타임,담당자\n\
               2025-03-02,WB-A100,E1023,본딩 압력 초과,Capillary 교체,45분,김철수\n\
               2025-04-11,DA-200,ALM-102,진공 저하,패드 청소,10,이영희\n";
    let dry = s.import_csv_bytes(csv.as_bytes(), &ImportOptions { dry_run: true, ..Default::default() }).unwrap();
    assert_eq!(dry.imported, 2);
    assert_eq!(s.status().unwrap().cases, 0);

    let r = s.import_csv_bytes(csv.as_bytes(), &ImportOptions::default()).unwrap();
    assert_eq!(r.imported, 2);
    let again = s.import_csv_bytes(csv.as_bytes(), &ImportOptions::default()).unwrap();
    assert_eq!(again.imported, 0);
    assert_eq!(again.skipped_duplicate, 2);

    let hit = &s.search(&q("E1023")).unwrap().hits[0];
    assert_eq!(hit.author, "김철수");
    assert!(hit.created_at.starts_with("2025-03-02"));
    assert_eq!(hit.downtime_min, Some(45));
    assert_eq!(hit.status, Status::Resolved);
    // 발생일 기준 폴더에 저장
    assert!(share.path().join("cases/2025/03").is_dir());
}

#[test]
fn get_highlights_and_similar() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut s = pc(share.path(), local.path(), "a", "김철수");
    let log = "10:00:01 start\n10:00:02 [ERR] E1023 Bond force over limit: 150g\n10:00:03 head stop";
    let a = s.create(&draft("WB-A100", "E1023", "본딩 알람", log, "Capillary 교체")).unwrap();
    let b = s.create(&draft("WB-A100", "E1023", "본딩 알람 재발", "", "트랜스듀서 점검")).unwrap();
    s.create(&draft("DA-200", "ALM-102", "진공", "", "청소")).unwrap();

    let d = s.get(&a.id, Some("[ERR] E1023 Bond force over limit: 151g")).unwrap();
    assert_eq!(d.highlight_lines, vec![1]);
    assert!(!d.from_cache);

    let sim = s.similar(&a.id, 3).unwrap();
    assert_eq!(sim[0].id, b.id);
    assert!(sim.iter().all(|h| h.id != a.id));
}

#[test]
fn offline_share_still_searches_local_cache() {
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let idx = local.path().join("i.sqlite");
    let id = {
        let mut s = Store::open(share.path(), &idx, "김철수").unwrap();
        s.create(&draft("WB-A100", "E1023", "본딩 알람", "", "Capillary 교체")).unwrap().id
    };
    // 공유폴더가 사라진 상황 (NAS 꺼짐)
    let gone = share.path().to_path_buf();
    drop(share);
    let mut s = Store::open(&gone, &idx, "김철수").unwrap();
    assert!(s.offline.is_some());
    assert_eq!(s.search(&q("E1023")).unwrap().hits.len(), 1);
    let d = s.get(&id, None).unwrap();
    assert!(d.from_cache);
    assert!(matches!(s.create(&draft("X", "", "a", "", "b")), Err(StoreError::Io { .. })));
    assert!(s.sync(SyncMode::Quick).is_err());
}

#[test]
fn compound_hangul_query_prefers_case_with_all_parts() {
    // "에폭시번짐" 처럼 붙여 쓴 검색어: "번짐" 까지 들어 있는 케이스가 "에폭시" 만 있는 케이스보다 위
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut s = pc(share.path(), local.path(), "a", "박준서");
    let wrong = s.create(&draft("DA-200", "", "에폭시 도포량 부족", "", "노즐 교체")).unwrap();
    let right = s
        .create(&draft("DA-200", "", "에폭시 번짐 (블리드) 불량, 큐어 전 대기 시간 과다로 라인 정체", "", "큐어 대기 30분 이내로 운영 규칙 변경"))
        .unwrap();
    let r = s.search(&q("에폭시번짐")).unwrap();
    let ids: Vec<&str> = r.hits.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(ids.first(), Some(&right.id.as_str()), "순위: {ids:?} (오답 {})", wrong.id);
}

#[test]
fn csv_duplicate_check_follows_share_not_stale_index() {
    // 가져온 케이스 파일을 누가 공유폴더에서 지웠는데 이 PC 인덱스는 아직 모르는 상태:
    // 다시 가져올 때 "중복" 으로 건너뛰면 안 됨 (공유폴더 기준으로 판단)
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut s = pc(share.path(), local.path(), "a", "박준서");
    let csv = "날짜,장비,에러코드,증상,조치\n2025-03-02,WB-A100,E1023,본딩 압력 초과,Capillary 교체\n";
    assert_eq!(s.import_csv_bytes(csv.as_bytes(), &ImportOptions::default()).unwrap().imported, 1);
    std::fs::remove_dir_all(share.path().join("cases")).unwrap();
    let again = s.import_csv_bytes(csv.as_bytes(), &ImportOptions { dry_run: true, ..Default::default() }).unwrap();
    assert_eq!((again.imported, again.skipped_duplicate), (1, 0));
}

#[test]
fn removed_folders_are_dropped_from_index() {
    // 월 폴더 통째로 삭제(빠른 동기화로도 반영) → cases 폴더 통째로 삭제 → 되살리면 다시 들어옴
    let share = tempfile::tempdir().unwrap();
    let local = tempfile::tempdir().unwrap();
    let mut s = pc(share.path(), local.path(), "a", "박준서");
    let csv = "날짜,장비,에러코드,증상,조치\n\
               2025-03-02,WB-A100,E1023,본딩 압력 초과,Capillary 교체\n\
               2025-04-11,DA-200,ALM-102,진공 저하,패드 청소\n";
    s.import_csv_bytes(csv.as_bytes(), &ImportOptions::default()).unwrap();
    assert_eq!(s.status().unwrap().cases, 2);

    let backup = local.path().join("backup");
    std::fs::create_dir_all(&backup).unwrap();
    std::fs::rename(share.path().join("cases/2025/03"), backup.join("03")).unwrap();
    let r = s.sync(SyncMode::Quick).unwrap();
    assert_eq!(r.removed, 1);
    assert_eq!(s.status().unwrap().cases, 1);
    assert!(s.search(&q("E1023")).unwrap().hits.is_empty());

    std::fs::remove_dir_all(share.path().join("cases")).unwrap();
    assert_eq!(s.sync(SyncMode::Quick).unwrap().removed, 1);
    assert_eq!(s.status().unwrap().cases, 0);

    // 백업에서 되살리면 빠른 동기화로 다시 들어옴 (예전 폴더 시각이 남아 건너뛰지 않음)
    std::fs::create_dir_all(share.path().join("cases/2025")).unwrap();
    std::fs::rename(backup.join("03"), share.path().join("cases/2025/03")).unwrap();
    assert_eq!(s.sync(SyncMode::Quick).unwrap().added, 1);
    assert_eq!(s.search(&q("E1023")).unwrap().hits.len(), 1);
}
