//! TDFix 개발·튜닝용 CLI.
//!
//! 예)
//!   tdfix-cli --share samples/share normalize samples/logs/wb_e1023.log
//!   tdfix-cli --share samples/share search samples/logs/wb_e1023.log
//!   tdfix-cli --share samples/share eval samples/golden.toml
//!   tdfix-cli --share /tmp/share import history.csv --dry-run
//!   tdfix-cli --share /tmp/big synth 10000 && tdfix-cli --share /tmp/big bench
//!   tdfix-cli serve --share samples/share --ui ui/dist      (브라우저로 화면 개발·확인)

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use serde::Deserialize;
use tdfix_core::{analyze, CaseDraft, Status};
use tdfix_service::App;
use tdfix_store::{settings, ImportOptions, SearchQuery, Settings, Store, SyncMode};

#[derive(Parser)]
#[command(name = "tdfix-cli", version, about = "TDFix 장비 에러 조치이력 검색기 - 개발·튜닝용 CLI")]
struct Cli {
    /// 공유폴더 경로 (없으면 로컬 설정의 경로)
    #[arg(long, global = true)]
    share: Option<PathBuf>,
    /// 로컬 인덱스 경로 (없으면 공유폴더별 임시 인덱스)
    #[arg(long, global = true)]
    index: Option<PathBuf>,
    /// 작성자 이름
    #[arg(long, global = true, default_value = "cli")]
    user: String,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// 코드 추출·정규화 결과 보기 (패턴 튜닝용). 파일 또는 - (표준입력)
    Normalize { input: String },
    /// 로그 파일·텍스트로 검색
    Search {
        /// 파일 경로, - (표준입력), 또는 검색어 그대로
        input: String,
        #[arg(long, default_value = "")]
        model: String,
        #[arg(long, default_value = "")]
        unit: String,
        #[arg(long)]
        only_model: bool,
        #[arg(long, default_value_t = 10)]
        limit: usize,
        /// JSON 으로 출력
        #[arg(long)]
        json: bool,
    },
    /// 케이스 1건 등록 (JSON 파일: CaseDraft 형식)
    Add { draft_json: PathBuf },
    /// 기존 조치이력 CSV 가져오기
    Import {
        csv: PathBuf,
        #[arg(long, default_value = "")]
        default_model: String,
        #[arg(long)]
        dry_run: bool,
    },
    /// 공유폴더 → 로컬 인덱스 동기화
    Sync {
        #[arg(long)]
        quick: bool,
    },
    /// 로컬 인덱스 재생성
    Rebuild,
    /// 인덱스 상태
    Status,
    /// 검색 정답 세트로 상위 5위 적중률 측정
    Eval {
        golden: PathBuf,
        /// 상위 5위 적중률이 이보다 낮으면 실패 종료 (0~1)
        #[arg(long, default_value_t = 0.0)]
        min_hit5: f64,
    },
    /// 성능 측정용 합성 케이스 생성
    Synth {
        count: usize,
        #[arg(long, default_value_t = 42)]
        seed: u64,
    },
    /// 검색 응답 시간 측정
    Bench {
        #[arg(long, default_value_t = 200)]
        queries: usize,
    },
    /// 개발용 HTTP 서버 (화면을 브라우저로 띄워 확인). 127.0.0.1 에서만 받음
    Serve {
        #[arg(long, default_value_t = 8765)]
        port: u16,
        /// 빌드된 화면 폴더 (ui/dist)
        #[arg(long)]
        ui: Option<PathBuf>,
        /// 설정·인덱스를 둘 로컬 폴더 (기본: 개발용 임시 폴더)
        #[arg(long)]
        local_dir: Option<PathBuf>,
    },
}

fn read_input(input: &str) -> Result<String> {
    if input == "-" {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s)?;
        return Ok(s);
    }
    let p = Path::new(input);
    if p.is_file() {
        let bytes = std::fs::read(p).with_context(|| format!("읽기 실패: {input}"))?;
        return Ok(tdfix_store::import::decode(&bytes).0);
    }
    Ok(input.to_string())
}

fn share_root(cli: &Cli) -> Result<PathBuf> {
    if let Some(s) = &cli.share {
        return Ok(s.clone());
    }
    let s = Settings::load();
    if s.share_root.trim().is_empty() {
        bail!("--share 로 공유폴더를 지정하거나 앱에서 먼저 설정하세요");
    }
    Ok(PathBuf::from(s.share_root))
}

fn index_path(cli: &Cli, share: &Path) -> PathBuf {
    if let Some(p) = &cli.index {
        return p.clone();
    }
    // 공유폴더마다 별도 인덱스 (앱의 인덱스와 섞이지 않게)
    let key = tdfix_core::config::fnv1a64(share.display().to_string().as_bytes());
    std::env::temp_dir().join("tdfix-cli").join(format!("{key:016x}.sqlite"))
}

fn open_store(cli: &Cli) -> Result<Store> {
    let share = share_root(cli)?;
    let idx = index_path(cli, &share);
    let mut st = Store::open(&share, &idx, &cli.user)?;
    if let Some(off) = &st.offline {
        bail!("공유폴더에 접근할 수 없습니다: {off}");
    }
    st.sync(SyncMode::Full)?;
    Ok(st)
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match &cli.cmd {
        Cmd::Normalize { input } => {
            let text = read_input(input)?;
            let cfg = match &cli.share {
                Some(s) => match std::fs::read_to_string(s.join("config/patterns.toml")) {
                    Ok(t) => tdfix_core::Config::from_toml(&t)?,
                    Err(_) => tdfix_core::Config::default_config(),
                },
                None => tdfix_core::Config::default_config(),
            };
            let a = analyze(&cfg, &text);
            println!("코드: {}", if a.codes.is_empty() { "(없음)".into() } else { a.codes.join(", ") });
            println!("정규화 ({}줄):", a.lines.len());
            for l in &a.lines {
                println!("  {l}");
            }
            let t = tdfix_core::terms::query_terms(&cfg, &text);
            println!("FTS 검색어: {:?}", t.fts);
            println!("LIKE 검색어: {:?}", t.like);
        }
        Cmd::Search { input, model, unit, only_model, limit, json } => {
            let mut st = open_store(&cli)?;
            let q = SearchQuery {
                text: read_input(input)?,
                equip_model: model.clone(),
                equip_unit: unit.clone(),
                only_model: *only_model,
                limit: Some(*limit),
                ..Default::default()
            };
            let r = st.search(&q)?;
            if *json {
                println!("{}", serde_json::to_string_pretty(&r)?);
                return Ok(());
            }
            println!(
                "코드 {:?} · 로그 {}줄 · 후보 {}건 · {:.1}ms",
                r.codes, r.line_count, r.candidates, r.took_ms
            );
            for (i, h) in r.hits.iter().enumerate() {
                println!(
                    "{:>2}. [{:>5.1}] {} {} {} | {} → {}",
                    i + 1,
                    h.score.total,
                    h.equip_model,
                    h.equip_unit,
                    h.error_codes.join(","),
                    one_line(&h.symptom, 30),
                    one_line(&h.action, 40)
                );
                println!(
                    "      코드 {:.0} 장비 {:.0} 패턴 {:.1} 본문 {:.1} 도움 {:.0} 감점 {:.1} · {}  ({})",
                    h.score.code,
                    h.score.equip,
                    h.score.pattern,
                    h.score.text,
                    h.score.helpful,
                    h.score.penalty,
                    h.reasons.join(" · "),
                    h.id
                );
            }
        }
        Cmd::Add { draft_json } => {
            let mut st = open_store(&cli)?;
            let d: CaseDraft = serde_json::from_str(&std::fs::read_to_string(draft_json)?)?;
            let c = st.create(&d)?;
            println!("등록: {} ({})", c.id, c.rel_path());
        }
        Cmd::Import { csv, default_model, dry_run } => {
            let mut st = open_store(&cli)?;
            let r = st.import_csv(csv, &ImportOptions { default_model: default_model.clone(), dry_run: *dry_run })?;
            println!("인코딩 {} · 구분자 {}", r.encoding, r.delimiter);
            for (h, f) in &r.mapping {
                println!("  {h} → {f}");
            }
            if !r.unmapped.is_empty() {
                println!("  (무시한 열: {})", r.unmapped.join(", "));
            }
            println!(
                "{}행 중 {} {}건, 중복 {}건, 실패 {}건",
                r.total_rows,
                if *dry_run { "가져올 예정" } else { "가져옴" },
                r.imported,
                r.skipped_duplicate,
                r.failed.len()
            );
            for f in &r.failed {
                println!("  {}행: {}", f.row, f.message);
            }
        }
        Cmd::Sync { quick } => {
            let share = share_root(&cli)?;
            let mut st = Store::open(&share, &index_path(&cli, &share), &cli.user)?;
            let r = st.sync(if *quick { SyncMode::Quick } else { SyncMode::Full })?;
            println!("{}", serde_json::to_string_pretty(&r)?);
        }
        Cmd::Rebuild => {
            let share = share_root(&cli)?;
            let mut st = Store::open(&share, &index_path(&cli, &share), &cli.user)?;
            let r = st.rebuild()?;
            println!("재생성: {}건, {}ms", r.added, r.took_ms);
        }
        Cmd::Status => {
            let st = open_store(&cli)?;
            println!("{}", serde_json::to_string_pretty(&st.status()?)?);
        }
        Cmd::Eval { golden, min_hit5 } => {
            let mut st = open_store(&cli)?;
            let base = golden.parent().unwrap_or(Path::new("."));
            let r = eval(&mut st, golden, base)?;
            if r.hit5 < *min_hit5 {
                bail!("상위 5위 적중률 {:.1}% < 기준 {:.1}%", r.hit5 * 100.0, min_hit5 * 100.0);
            }
        }
        Cmd::Synth { count, seed } => {
            let share = share_root(&cli)?;
            std::fs::create_dir_all(&share)?;
            let mut st = Store::open(&share, &index_path(&cli, &share), &cli.user)?;
            let t0 = Instant::now();
            synth(&mut st, *count, *seed)?;
            println!("합성 케이스 {}건 생성: {:.1}s", count, t0.elapsed().as_secs_f64());
        }
        Cmd::Bench { queries } => {
            let mut st = open_store(&cli)?;
            bench(&mut st, *queries)?;
        }
        Cmd::Serve { port, ui, local_dir } => {
            let local = local_dir.clone().unwrap_or_else(|| std::env::temp_dir().join("tdfix-dev-local"));
            std::fs::create_dir_all(&local)?;
            if let Some(share) = &cli.share {
                Settings { share_root: share.canonicalize()?.display().to_string(), user_name: cli.user.clone() }
                    .save_to(&local.join("settings.toml"))?;
            }
            let app = App::start_in(local, true);
            serve(app, *port, ui.clone())?;
        }
    }
    Ok(())
}

fn one_line(s: &str, n: usize) -> String {
    let t: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > n {
        format!("{}…", t.chars().take(n).collect::<String>())
    } else {
        t
    }
}

// ───────────── 검색 정답 세트 ─────────────

#[derive(Deserialize)]
struct Golden {
    #[serde(rename = "case")]
    cases: Vec<GoldenCase>,
}

#[derive(Deserialize)]
struct GoldenCase {
    name: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    query_file: String,
    #[serde(default)]
    equip_model: String,
    /// 정답 케이스 id (여럿이면 그중 하나라도 상위 5위)
    expect: Vec<String>,
}

pub struct EvalResult {
    pub hit1: f64,
    pub hit5: f64,
    pub mrr: f64,
}

fn eval(st: &mut Store, golden: &Path, base: &Path) -> Result<EvalResult> {
    let g: Golden = toml::from_str(&std::fs::read_to_string(golden)?).context("정답 세트 형식 오류")?;
    let (mut h1, mut h5, mut rr) = (0usize, 0usize, 0.0f64);
    let mut worst_ms: f64 = 0.0;
    for c in &g.cases {
        let text = if !c.query_file.is_empty() {
            tdfix_store::import::decode(&std::fs::read(base.join(&c.query_file))?).0
        } else {
            c.query.clone()
        };
        let r = st.search(&SearchQuery {
            text,
            equip_model: c.equip_model.clone(),
            limit: Some(20),
            ..Default::default()
        })?;
        worst_ms = worst_ms.max(r.took_ms);
        let rank = r.hits.iter().position(|h| c.expect.contains(&h.id)).map(|i| i + 1);
        let mark = match rank {
            Some(1) => "✔ 1위",
            Some(r) if r <= 5 => "✔ 5위내",
            Some(_) => "✘ 5위밖",
            None => "✘ 없음",
        };
        if rank == Some(1) {
            h1 += 1;
        }
        if rank.map(|r| r <= 5).unwrap_or(false) {
            h5 += 1;
        }
        if let Some(r) = rank {
            rr += 1.0 / r as f64;
        }
        println!(
            "{:<10} {:>3}  {}",
            mark,
            rank.map(|r| r.to_string()).unwrap_or("-".into()),
            c.name
        );
    }
    let n = g.cases.len().max(1) as f64;
    let res = EvalResult { hit1: h1 as f64 / n, hit5: h5 as f64 / n, mrr: rr / n };
    println!(
        "\n{}건 · 1위 적중 {:.1}% · 상위 5위 적중 {:.1}% · MRR {:.3} · 최대 응답 {:.1}ms",
        g.cases.len(),
        res.hit1 * 100.0,
        res.hit5 * 100.0,
        res.mrr,
        worst_ms
    );
    Ok(res)
}

// ───────────── 합성 데이터·성능 측정 ─────────────

/// 결정적 난수 (외부 크레이트 없이)
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[(self.next() % xs.len() as u64) as usize]
    }
    fn range(&mut self, a: u64, b: u64) -> u64 {
        a + self.next() % (b - a + 1)
    }
}

const MODELS: &[(&str, &str)] =
    &[("WB-A100", "Wire Bond"), ("DA-200", "Die Attach"), ("SAW-3", "Saw"), ("MD-50", "Mold"), ("TH-8", "Test")];
const MSGS: &[&str] = &[
    "Bond force over limit", "Wire feed error", "Pick-up vacuum low", "Blade breakage detected",
    "Cutting water flow low", "Mold temperature out of range", "Socket contact fail", "Servo amp alarm",
    "Pattern recognition fail", "Ejector pin height error", "Transfer pressure low", "Jam at input shuttle",
    "Spindle current high", "Heater thermocouple open", "Communication timeout", "Door interlock open",
];
const SYMPTOMS: &[&str] = &[
    "알람 연속 발생", "설비 정지", "생산 중 간헐적 정지", "초기화 후 재발", "모터 이상음", "진공 센서 이상",
    "온도 상승", "압력 저하", "인식 불량 증가", "자재 걸림",
];
const ACTIONS: &[&str] = &[
    "부품 교체 후 정상", "센서 청소 및 재조정", "케이블 재체결", "파라미터 재설정", "캘리브레이션 실시",
    "필터 교체", "윤활 및 가이드 청소", "티칭 재실시",
];

fn synth(st: &mut Store, count: usize, seed: u64) -> Result<()> {
    let mut rng = Rng(seed.max(1));
    for i in 0..count {
        let (model, process) = *rng.pick(MODELS);
        let code_n = rng.range(1000, 1400);
        let code = format!("E{code_n}");
        let msg = *rng.pick(MSGS);
        let mut log = String::new();
        let lines = rng.range(20, 45);
        for j in 0..lines {
            let other = *rng.pick(MSGS);
            log.push_str(&format!(
                "2026-{:02}-{:02} {:02}:{:02}:{:02}.{:03} [{}] {} {}: {}.{}{} (LOT AB{:05}) step={} addr=0x{:04X}\n",
                rng.range(1, 12),
                rng.range(1, 28),
                rng.range(0, 23),
                rng.range(0, 59),
                rng.range(0, 59),
                rng.range(0, 999),
                if j == lines / 2 { "ERR" } else { "INF" },
                if j == lines / 2 { code.as_str() } else { "" },
                if j == lines / 2 { msg } else { other },
                rng.range(1, 300),
                rng.range(0, 9),
                *rng.pick(&["g", "kPa", "ms", "mm", "℃"]),
                rng.range(0, 99999),
                rng.range(1, 40),
                rng.range(0, 65535)
            ));
        }
        let d = CaseDraft {
            equip_model: model.into(),
            equip_unit: format!("{}호기", rng.range(1, 12)),
            process: process.into(),
            error_codes: vec![code.clone()],
            symptom: format!("{} {}", msg, rng.pick(SYMPTOMS)),
            raw_log: log,
            cause: format!("{} 관련 부품 마모", msg),
            action: rng.pick(ACTIONS).to_string(),
            parts: vec![],
            downtime_min: Some(rng.range(5, 240) as u32),
            status: if i % 17 == 0 { Status::Open } else { Status::Resolved },
            tags: vec![],
        };
        st.create(&d)?;
        if (i + 1) % 1000 == 0 {
            eprintln!("  {}건…", i + 1);
        }
    }
    Ok(())
}

fn bench(st: &mut Store, queries: usize) -> Result<()> {
    let mut rng = Rng(7);
    let mut kinds: Vec<(&str, Vec<f64>)> = vec![("로그 붙여넣기", vec![]), ("코드만", vec![]), ("한글 2글자", vec![]), ("영문 구절", vec![])];
    for i in 0..queries {
        let k = i % kinds.len();
        let text = match k {
            0 => {
                let msg = *rng.pick(MSGS);
                let mut s = String::new();
                for _ in 0..6 {
                    s.push_str(&format!(
                        "2026-12-04 13:{:02}:{:02} [ERR] E{} {}: {}.{}g (LOT CD{:05})\n",
                        rng.range(0, 59),
                        rng.range(0, 59),
                        rng.range(1000, 1400),
                        msg,
                        rng.range(1, 300),
                        rng.range(0, 9),
                        rng.range(0, 99999)
                    ));
                }
                s
            }
            1 => format!("E{}", rng.range(1000, 1400)),
            2 => rng.pick(&["진공", "알람", "정지", "온도", "압력"]).to_string(),
            _ => rng.pick(MSGS).to_string(),
        };
        let t0 = Instant::now();
        let r = st.search(&SearchQuery { text, ..Default::default() })?;
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let _ = r.hits.len();
        kinds[k].1.push(ms);
    }
    let (cases, _) = st.index.counts()?;
    println!("케이스 {cases}건, 검색 {queries}회");
    for (name, mut v) in kinds {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let p = |q: f64| v[((v.len() as f64 - 1.0) * q).round() as usize];
        println!("  {:<10} p50 {:>7.1}ms  p95 {:>7.1}ms  max {:>7.1}ms", name, p(0.5), p(0.95), p(1.0));
    }
    let size = std::fs::metadata(st.index.path()).map(|m| m.len()).unwrap_or(0);
    println!("  인덱스 크기 {:.1}MB", size as f64 / 1_048_576.0);
    Ok(())
}

// ───────────── 개발용 HTTP 서버 ─────────────

fn serve(app: Arc<App>, port: u16, ui: Option<PathBuf>) -> Result<()> {
    let addr = format!("127.0.0.1:{port}");
    let server = tiny_http::Server::http(&addr).map_err(|e| anyhow::anyhow!("{e}"))?;
    println!("TDFix 개발 서버: http://{addr}  (로컬 폴더 설정: {})", settings::local_dir().display());
    for mut req in server.incoming_requests() {
        let url = req.url().split('?').next().unwrap_or("/").to_string();
        let json_header =
            tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]).unwrap();
        if let Some(cmd) = url.strip_prefix("/api/") {
            let mut body = String::new();
            let _ = req.as_reader().read_to_string(&mut body);
            let args: serde_json::Value = if body.trim().is_empty() {
                serde_json::Value::Null
            } else {
                serde_json::from_str(&body).unwrap_or(serde_json::Value::Null)
            };
            let (code, out) = match app.dispatch(cmd, args) {
                Ok(v) => (200, v),
                Err(e) => (400, serde_json::to_value(e).unwrap_or_default()),
            };
            let resp = tiny_http::Response::from_string(out.to_string())
                .with_status_code(code)
                .with_header(json_header);
            let _ = req.respond(resp);
            continue;
        }
        // 정적 파일 (ui/dist)
        let Some(dir) = &ui else {
            let _ = req.respond(tiny_http::Response::from_string("TDFix dev server: /api/<command>").with_status_code(404));
            continue;
        };
        let rel = if url == "/" { "index.html".to_string() } else { url.trim_start_matches('/').to_string() };
        if rel.contains("..") {
            let _ = req.respond(tiny_http::Response::empty(400));
            continue;
        }
        let path = dir.join(&rel);
        let path = if path.is_file() { path } else { dir.join("index.html") };
        match std::fs::read(&path) {
            Ok(bytes) => {
                let ct = match path.extension().and_then(|e| e.to_str()) {
                    Some("html") => "text/html; charset=utf-8",
                    Some("js") => "text/javascript; charset=utf-8",
                    Some("css") => "text/css; charset=utf-8",
                    Some("svg") => "image/svg+xml",
                    Some("png") => "image/png",
                    Some("ico") => "image/x-icon",
                    _ => "application/octet-stream",
                };
                let h = tiny_http::Header::from_bytes(&b"Content-Type"[..], ct.as_bytes()).unwrap();
                let _ = req.respond(tiny_http::Response::from_data(bytes).with_header(h));
            }
            Err(_) => {
                let _ = req.respond(tiny_http::Response::empty(404));
            }
        }
    }
    Ok(())
}
