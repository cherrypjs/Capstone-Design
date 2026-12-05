# TDFix — 장비 에러 조치이력 검색기

설비 알람·로그를 붙여넣으면 **예전에 같은(비슷한) 에러를 어떻게 고쳤는지** 바로 찾아 주는 팀용 데스크톱 앱.
서버 없이 **팀 공유폴더 + 각 PC의 로컬 검색 인덱스**로 동작한다.

```
[붙여넣기] → 코드 추출·로그 정규화 → 로컬 인덱스 검색(1초 이내) → 유사 케이스 + 조치 내용
                                                   ↑ 5분마다 공유폴더와 동기화
조치 후 [이 내용으로 새 케이스 등록] → 공유폴더에 JSON 1건 저장 → 다른 PC가 다음 동기화 때 받음
```

| 로그 붙여넣기 → 유사 케이스 | 상세 (겹치는 로그 줄 강조) | 검색 내용으로 새 등록 |
|---|---|---|
| ![검색](docs/screenshots/1-search.png) | ![상세](docs/screenshots/2-case.png) | ![등록](docs/screenshots/3-new-case.png) |

(화면의 데이터는 `samples/` 의 합성 데이터)

## 사용자용

### 설치·배포

1. GitHub Actions 의 최신 실행 → Artifacts → **TDFix-windows-x64** 를 받는다.
   (`TDFix.exe`, `tdfix-cli.exe`, `patterns.toml.example`, 이 문서, 체험용 `START-HERE.txt`·`sample-share`·`sample-logs`·`sample-history.csv`)
   **혼자 먼저 써 보려면** 압축을 풀고 `START-HERE.txt` 대로: 설정에서 공유폴더를 `sample-share` 로 지정하면 샘플 33건으로 바로 검색해 볼 수 있다.
2. `TDFix.exe` 를 팀 공유폴더의 `app\` 같은 곳에 두고, 각자 바탕화면에 바로가기를 만든다.
   설치 없이 실행된다. Windows 10/11 에 기본으로 들어 있는 WebView2 를 쓴다.
   (WebView2 가 없는 PC는 **TDFix-setup-windows-x64** 설치 파일을 쓰면 자동으로 설치된다.)
3. 처음 실행하면 설정 화면이 뜬다. **공유폴더 경로**(예: `\\fileserver\설비팀\TDFix`)와 **이름**을 넣고 저장.
   팀원 모두 같은 경로를 넣는다. 폴더 안에 `cases\`, `config\`, `feedback\` 이 자동으로 생긴다.

### 쓰는 법

| 하고 싶은 것 | 방법 |
|---|---|
| 검색 | 앱을 켜면 커서가 입력 칸에 있음 → 알람/로그를 `Ctrl+V`. 증상을 한글로 쳐도 됨 (예: `진공 센서 이상`) |
| 결과 고르기 | `Ctrl+↑/↓` 로 이동, `Ctrl+Enter` 로 열기 (입력 칸 밖에서는 `↑/↓`, `Enter`) |
| 같은 기종만 | 오른쪽 **장비 기종**에 기종 입력 → 같은 기종에 점수 가산. **이 기종만** 체크하면 다른 기종은 숨김 |
| 상세 화면 | 겹치는 로그 줄이 노란색으로 강조됨. 해결에 도움이 됐으면 **👍 도움됨** (다음 검색 순위에 반영) |
| 새 케이스 | 조치 후 검색 화면의 **이 내용으로 새 케이스 등록** (`Ctrl+N`). 붙여넣은 로그·코드·기종이 미리 채워져 있음. 필수는 *장비 기종*, *조치*, *증상 또는 로그* |
| 수정 | 상세 화면에서 **수정** (`E`). 다른 사람이 먼저 고쳤으면 항목별 비교 화면이 뜸 |
| 삭제 | 상세 화면 **삭제** → 검색에서만 빠지고 파일은 남음. 다시 열어 **복구** 가능 |
| 기존 엑셀 이력 | 엑셀에서 *다른 이름으로 저장 → CSV* → 설정 화면 **기존 조치이력 가져오기** → 미리 보기 확인 후 실행. UTF-8/CP949·쉼표/탭 자동 인식, 같은 파일을 다시 넣어도 중복은 건너뜀 |

단축키: `Ctrl+F` 검색 화면, `Ctrl+N` 새 케이스, `Ctrl+S` 저장, `Esc` 취소/뒤로.

### 점수 읽는 법

결과 왼쪽 숫자(0~100 정도)는 아래를 더한 값. 숫자 위에 마우스를 올리면 내역이 보인다.

- 에러코드 일치 40 · 같은 기종 10 (+같은 호기 5) · 로그 줄 패턴 일치 25 · 본문 단어 일치 15
- 도움됨 1회당 +1 (최대 5) · 미해결 −5 · 1년 지날 때마다 −1 (최대 5)

가중치와 코드·마스킹 규칙은 공유폴더의 `config\patterns.toml` 한 파일로 팀 전체가 같이 바꾼다
(없으면 기본값. 예시는 `patterns.toml.example`). 바꾸면 각 PC가 다음 동기화 때 인덱스를 자동으로 다시 만든다.

### 공유폴더 구조

```
TDFix\
  cases\2026\12\01KX....json   케이스 1건 = 파일 1개 (ULID 파일명이라 동시에 저장해도 안 겹침)
  config\patterns.toml         에러코드 패턴·마스킹 규칙·점수 가중치 (선택)
  feedback\홍길동.jsonl         도움됨 기록 (사람별 파일)
```

- 각 PC의 검색 인덱스는 `%LOCALAPPDATA%\TDFix\index.sqlite`. 지워도 공유폴더에서 다시 만든다 (설정 → 인덱스 재구축).
- 공유폴더 연결이 끊기면 마지막으로 받아 둔 내용으로 **검색만** 된다. 등록·수정은 연결된 뒤에.
- 백업은 공유폴더 `TDFix\` 폴더만 복사하면 된다.

## 개발자용

### 구조

```
crates/core      에러코드 추출 · 로그 정규화(마스킹) · 검색어 · 점수 계산 (I/O 없음)
crates/store     공유폴더 JSON 저장 · 로컬 SQLite(FTS5 trigram) 인덱스 · 동기화 · CSV 가져오기
crates/service   App::dispatch(명령, JSON) — 화면이 부르는 API 전부. 백그라운드 동기화 스레드
crates/cli       tdfix-cli: 튜닝·평가·벤치마크·개발 서버
src-tauri        데스크톱 앱 껍데기 (invoke('api') → App::dispatch)
ui               Svelte 5 + Vite 화면 (검색·상세·등록/수정·설정)
samples          합성 샘플 데이터 (generate.py 로 생성, 실제 데이터 아님)
```

### 자주 쓰는 명령

```bash
cargo test --release
```

```bash
cargo run --release -p tdfix-cli -- --share samples/share eval samples/golden.toml
```

```bash
cargo run --release -p tdfix-cli -- normalize samples/logs/wb_e1023_new.log
```

```bash
cargo run --release -p tdfix-cli -- --share samples/share search samples/logs/da_vac_collet.log
```

화면 개발 (브라우저에서 확인): 개발 서버를 띄우고 Vite 를 같이 돌린다. `serve` 는 127.0.0.1 에서만 받는다.
`samples/share` 를 직접 쓰면 테스트 중 등록한 케이스가 샘플에 섞이므로 복사본을 쓴다.

```bash
cp -r samples/share /tmp/tdfix-share && cargo run --release -p tdfix-cli -- --user 개발자 serve --share /tmp/tdfix-share
```

```bash
cd ui && npm install && npm run dev
```

→ http://localhost:5173 (Vite 가 `/api` 를 8765 포트로 넘김). 빌드된 화면을 바로 보려면 `npm run build` 후 `serve --ui ui/dist` → http://127.0.0.1:8765

데스크톱 앱 (Windows 는 WebView2, Linux 는 WebKitGTK 4.1 필요). 저장소 루트에서:

```bash
node ui/node_modules/@tauri-apps/cli/tauri.js dev
```

```bash
node ui/node_modules/@tauri-apps/cli/tauri.js build --no-bundle
```

성능 확인 (합성 1만 건):

```bash
cargo run --release -p tdfix-cli -- --share /tmp/tdfix-bench synth 10000 && cargo run --release -p tdfix-cli -- --share /tmp/tdfix-bench bench
```

### 검색 품질 회귀 테스트

`samples/golden.toml` 은 "이 로그를 넣으면 이 케이스가 상위 5위 안에" 목록이다. `cargo test` 의
`crates/store/tests/golden.rs` 와 CI 가 매번 확인한다. 샘플 33건만으로는 쉬워서, CI 는 같은 코드·문구를 쓰는
합성 케이스 1만 건을 섞은 상태로도 한 번 더 평가한다 (상위 5위 90% 미만이면 실패). 정규화·점수 규칙을 바꿨다면 반드시 이 테스트를 통과시킬 것.
파일럿에서 "못 찾은 검색"이 나오면 여기에 한 줄씩 추가한다.
