//! 검색 품질 회귀 테스트: samples/golden.toml 의 "이 로그면 이 케이스가 상위 5위" 를 매 빌드마다 확인.
//! 점수 가중치·정규화 규칙을 바꿨다가 적중률이 떨어지면 여기서 걸림.

use std::path::{Path, PathBuf};

use tdfix_store::{SearchQuery, Store, SyncMode};

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples")
}

#[test]
fn golden_set_top5_hit_rate() {
    let local = tempfile::tempdir().unwrap();
    // 샘플 공유폴더를 복사해서 씀 (테스트가 samples 를 건드리지 않게)
    let share = local.path().join("share");
    copy_dir(&samples().join("share"), &share);
    let mut st = Store::open(&share, &local.path().join("index.sqlite"), "test").unwrap();
    let r = st.sync(SyncMode::Full).unwrap();
    assert!(r.issues.is_empty(), "{:?}", r.issues);
    assert!(r.added >= 30);

    let text = std::fs::read_to_string(samples().join("golden.toml")).unwrap();
    let golden: toml::Value = toml::from_str(&text).unwrap();
    let cases = golden["case"].as_array().unwrap();
    let mut misses = Vec::new();
    let mut top1 = 0;
    for c in cases {
        let name = c["name"].as_str().unwrap();
        let query = match c.get("query_file").and_then(|v| v.as_str()) {
            Some(f) => std::fs::read_to_string(samples().join(f)).unwrap(),
            None => c["query"].as_str().unwrap().to_string(),
        };
        let expect: Vec<String> =
            c["expect"].as_array().unwrap().iter().map(|v| v.as_str().unwrap().to_string()).collect();
        let resp = st
            .search(&SearchQuery {
                text: query,
                equip_model: c.get("equip_model").and_then(|v| v.as_str()).unwrap_or("").into(),
                limit: Some(5),
                ..Default::default()
            })
            .unwrap();
        assert!(resp.took_ms < 1000.0, "{name}: {}ms", resp.took_ms);
        match resp.hits.iter().position(|h| expect.contains(&h.id)) {
            Some(0) => top1 += 1,
            Some(_) => {}
            None => misses.push(name.to_string()),
        }
    }
    let n = cases.len();
    eprintln!("정답 세트 {n}건: 1위 {top1}건, 5위 밖 {}건", misses.len());
    assert!(misses.is_empty(), "상위 5위 밖: {misses:?}");
    // 1위 적중률이 크게 떨어지면 튜닝을 되돌아볼 것
    assert!(top1 as f64 / n as f64 >= 0.9, "1위 적중 {top1}/{n}");
}

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        let p = e.path();
        let dst = to.join(e.file_name());
        if p.is_dir() {
            copy_dir(&p, &dst);
        } else {
            std::fs::copy(&p, &dst).unwrap();
        }
    }
}

#[test]
fn recent_list_is_newest_first() {
    let local = tempfile::tempdir().unwrap();
    let share = local.path().join("share");
    copy_dir(&samples().join("share"), &share);
    let mut st = Store::open(&share, &local.path().join("index.sqlite"), "test").unwrap();
    st.sync(SyncMode::Full).unwrap();
    let r = st.search(&SearchQuery::default()).unwrap();
    assert_eq!(r.mode, "recent");
    assert!(r.hits.len() >= 30);
    let times: Vec<&str> = r.hits.iter().map(|h| h.updated_at.as_str()).collect();
    let mut sorted = times.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    assert_eq!(times, sorted, "최근 목록이 수정 시각 내림차순이 아님");
}
