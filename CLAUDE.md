# TDFix — 작업 규칙과 현재 상태

장비 에러 조치이력 검색기. 기준 문서는 claude.ai Docs 의 「장비 에러 조치이력 검색기 계획서」.
사용법·구조·명령은 README.md 참고. 이 파일은 코드를 고칠 때 지킬 것과 이어서 할 일만 적는다.

## 지킬 것

- **범위**: 계획서의 MVP(1~3단계)까지만. 통계·사진 첨부·xlsx 직접 읽기·동의어 사전 등 2단계는 파일럿 피드백 후에.
- **언어**: 주석·문서·화면 문구·오류 메시지는 한국어. 식별자(함수·변수·필드명)는 영어.
- **실제 데이터 금지**: 실제 설비 로그, 사람 이름, LOT/웨이퍼 ID, 설비 IP·호스트명을 커밋하지 않는다.
  `samples/` 는 전부 `samples/generate.py` 가 만든 합성 데이터다. 실제 데이터로 튜닝한 결과는 규칙(`patterns.toml`)만 반영.
- **공유폴더 쓰기**는 `Share::write_case` / `write_atomic`(임시 파일 → rename)으로만. 수정은 `rev` 확인 후(충돌이면 `StoreError::Conflict`).
  삭제는 `deleted: true`(소프트 삭제)이며 파일을 지우지 않는다.
- **Case JSON 호환**: 필드 추가는 `#[serde(default)]` 로. 모르는 필드는 `extra` 로 보존되므로 구버전 앱이 새 필드를 지우지 않는다.
- **버전 올리기**
  - 로그 정규화(`crates/core/src/normalize.rs`) 동작을 바꾸면 `NORMALIZER_VERSION`(`crates/core/src/lib.rs`)을 올린다 → 각 PC 인덱스가 자동 재생성됨.
  - SQLite 스키마를 바꾸면 `SCHEMA_VERSION`(`crates/store/src/index.rs`)을 올린다.
  - 검색어 분리(`terms.rs`)나 점수(`score.rs`, `search.rs`)는 검색할 때만 쓰므로 버전 변경 불필요.
- **검색 품질**: 정규화·검색어·점수를 바꾸면 `cargo test --release`(특히 `crates/store/tests/golden.rs`)와
  `tdfix-cli eval samples/golden.toml` 이 통과해야 한다. 샘플 33건만으로는 쉬우므로 합성 1만 건을 섞은 평가도 돌린다
  (`.github/workflows/build.yml` 의 "방해 케이스 1만 건" 단계와 같은 명령). 못 찾는 사례를 고칠 때는 golden.toml 에 먼저 추가.
- **동기화 삭제 판단**: 목록을 읽은 폴더 안에서 사라진 파일·하위 폴더만 지운 것으로 본다 (`sync.rs` 의 `is_gone`).
  목록을 못 읽은 폴더 아래는 판단하지 않는다 — 네트워크 오류로 인덱스를 지우지 않기 위해서.
- **화면 API**: 명령은 `crates/service/src/lib.rs` 의 `App::dispatch` 한 곳. 추가하면 `ui/src/lib/api.ts`·`types.ts` 도 같이.
  Tauri(`src-tauri`)와 개발 서버(`tdfix-cli serve`)가 같은 dispatch 를 쓰므로 브라우저에서 확인한 동작 = 앱 동작.
- **Svelte**: 결과 카드 등에 `.hit` 같은 전역 클래스(`app.css` 의 `.chip.hit`)와 같은 이름의 scoped 클래스를 쓰지 말 것 (스타일이 섞임).

## 확인 방법

```bash
cargo test --release
```

```bash
cd ui && npm run check && npm run build
```

화면 동작은 `tdfix-cli serve --share <샘플 복사본> --ui ui/dist` 를 띄우고 Playwright 로 확인했다
(검색 → 상세 → 도움됨 → 수정 → 검색 내용으로 새 등록 → 수정 충돌 비교 → CSV 미리 보기·가져오기).

## 현재 상태 (2026-12-05 재점검)

- 1단계 core·CLI, 2단계 공유폴더·인덱스·동기화·CSV, 3단계 Tauri 화면 4개 + Windows 빌드 워크플로 완료.
- 테스트 57개 통과 (3회 반복해도 같음).
- 검색 정확도 (전부 합성 데이터라 실제 적중률은 파일럿에서 확인해야 함)
  - 샘플 33건만: 정답 세트 26건 모두 1위. 단 쉬운 세트임 — 26건 중 10건은 그 코드를 가진 케이스가 하나뿐.
  - 샘플 + 같은 코드·문구를 쓰는 합성 1만 건: 1위 24/26 (92.3%). 놓친 2건은 코드·기종 없이 영문 알람 문구만
    넣은 질의인데 같은 문구 케이스가 약 600건씩 있어 구별할 정보가 없음. CI 가 이 조건으로 90% 미만이면 실패.
- 성능 (합성 1만 건, 로컬 디스크): 로그 붙여넣기 p95 63ms, 영문 구절 p95 82ms, 한글 붙여 쓴 말 최대 약 190ms,
  인덱스 222MB, 전체 재구축 9.5초(프로그램 실행 포함 14초), 빠른 동기화 6ms·전체 22ms. 공유폴더(SMB)에서는 동기화가 더 느림.

## 이어서 할 일

1. **0단계 확인 (실제 환경, 사람이 해야 함)**: 실제 공유폴더에서 쓰기 권한·지연, 백신/DLP 가 `.tmp → rename` 을 막지 않는지,
   PC들에 WebView2 가 있는지, exe 실행이 보안 정책에 막히지 않는지.
2. **실제 로그로 튜닝**: 설비별 실제 알람 몇 개로 `tdfix-cli normalize` 를 돌려 코드 패턴·마스킹 규칙을 공유폴더
   `config/patterns.toml` 에 맞춘다(예: 장비 고유 코드 형식, LOT 형식). 비식별 사례는 golden.toml 에 추가.
3. **기존 엑셀 이력 가져오기**: 실제 열 이름이 `crates/store/src/import.rs` 의 ALIASES 에 없으면 추가.
4. **Windows 실제 PC 확인**: CI 산출물로 설치 없이 실행·첫 설정·두 PC 동시 등록·네트워크 끊김 시 검색만 되는지.
5. 파일럿(2~3주) 후 2단계 우선순위 결정.
