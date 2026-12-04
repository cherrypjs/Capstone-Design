<script lang="ts">
  // 설정: 공유폴더 경로·사용자명 (첫 실행 때 반드시), 인덱스 상태·동기화·재구축, 기존 CSV 가져오기
  import { onMount } from 'svelte';
  import { api, isTauri, pickCsv, pickFolder } from '../lib/api';
  import { app, go, refreshRecent, refreshStatus, search, toast } from '../lib/state.svelte';
  import { STATUS_LABEL, dateTime, joinList } from '../lib/format';
  import type { ApiError, ImportReport } from '../lib/types';

  const st = $derived(app.status);
  const firstRun = $derived(!st?.configured);

  let shareRoot = $state('');
  let userName = $state('');
  let errors: Record<string, string> = $state({});
  let saving = $state(false);

  onMount(() => {
    shareRoot = st?.settings.share_root ?? '';
    userName = st?.settings.user_name ?? '';
  });

  async function browse() {
    const p = await pickFolder();
    if (p) shareRoot = p;
  }

  async function save() {
    errors = {};
    saving = true;
    try {
      app.status = await api.saveSettings(shareRoot, userName);
      toast('설정을 저장했습니다.');
      search.resp = null;
      refreshRecent();
      if (firstRun || app.status.configured) go({ name: 'search' });
    } catch (e) {
      const err = e as ApiError;
      if (err.kind === 'validation') for (const fe of err.errors ?? []) errors[fe.field] = fe.message;
      else toast(err.message, 'err');
    } finally {
      saving = false;
    }
  }

  async function syncNow(full: boolean) {
    try {
      app.status = await api.syncNow(full);
      toast(full ? '전체 동기화를 시작했습니다.' : '동기화를 시작했습니다.');
    } catch (e) {
      toast((e as ApiError).message, 'err');
    }
  }

  async function rebuild() {
    if (!confirm('이 PC의 검색 인덱스를 지우고 공유폴더에서 다시 만듭니다.\n(케이스 파일은 그대로입니다) 계속할까요?')) return;
    try {
      app.status = await api.rebuildIndex();
      toast('인덱스 재구축을 시작했습니다.');
    } catch (e) {
      toast((e as ApiError).message, 'err');
    }
  }

  // ── CSV 가져오기 ──
  let csvPath = $state('');
  let defaultModel = $state('');
  let report = $state<ImportReport | null>(null);
  let importing = $state(false);

  async function browseCsv() {
    const p = await pickCsv();
    if (p) {
      csvPath = p;
      report = null;
    }
  }

  async function runImport(dry: boolean) {
    if (!csvPath.trim()) {
      toast('CSV 파일 경로를 입력하세요.', 'err');
      return;
    }
    importing = true;
    try {
      report = await api.importCsv(csvPath, defaultModel, dry);
      if (!dry) {
        toast(`${report.imported}건을 가져왔습니다.`);
        search.resp = null;
        refreshRecent();
        refreshStatus();
      }
    } catch (e) {
      toast((e as ApiError).message, 'err');
    } finally {
      importing = false;
    }
  }
</script>

<section class="settings">
  <div class="top row">
    {#if !firstRun}<button class="ghost" onclick={() => go({ name: 'search' })}>← 검색으로</button>{/if}
    <h2>설정</h2>
  </div>

  {#if firstRun}
    <div class="banner info">
      처음 실행입니다. 팀 공유폴더 경로와 이름을 입력하세요. 케이스는 공유폴더에 저장되고, 검색은 이 PC의 인덱스로 합니다.
    </div>
  {/if}
  {#if st?.open_error}<div class="banner err">{st.open_error}</div>{/if}

  <div class="panel block">
    <h3>공유폴더 · 사용자</h3>
    <div class="form">
      <label class="field" class:invalid={errors.share_root}>
        <span class="lbl req">공유폴더 경로</span>
        <div class="row">
          <input class="mono" bind:value={shareRoot} placeholder={'예: \\\\fileserver\\설비팀\\TDFix  또는  Z:\\설비팀\\TDFix'} />
          {#if isTauri}<button type="button" onclick={browse}>찾아보기…</button>{/if}
        </div>
        {#if errors.share_root}<span class="field-err">{errors.share_root}</span>{/if}
        <span class="muted small">팀원 모두 같은 폴더를 지정합니다. 폴더 안에 cases/, config/, feedback/ 이 만들어집니다.</span>
      </label>
      <label class="field" class:invalid={errors.user_name}>
        <span class="lbl req">사용자명</span>
        <input bind:value={userName} placeholder="예: 홍길동" style="max-width: 240px" />
        {#if errors.user_name}<span class="field-err">{errors.user_name}</span>{/if}
        <span class="muted small">등록·수정한 사람으로 기록됩니다.</span>
      </label>
      <div class="row">
        <button class="primary" onclick={save} disabled={saving}>{saving ? '확인 중…' : '저장'}</button>
      </div>
    </div>
  </div>

  {#if st?.configured}
    <div class="panel block">
      <h3>검색 인덱스 (이 PC)</h3>
      {#if st.offline}
        <div class="banner warn">공유폴더 연결 끊김: {st.offline}. 이 PC에 저장된 사본으로 검색만 됩니다.</div>
      {/if}
      {#if st.index}
        <div class="facts">
          <div><span class="k">케이스</span>{st.index.cases.toLocaleString()}건 {#if st.index.deleted}<span class="muted">(삭제 {st.index.deleted}건 별도)</span>{/if}</div>
          <div><span class="k">마지막 동기화</span>{dateTime(st.index.last_sync) || '—'}</div>
          <div><span class="k">마지막 전체</span>{dateTime(st.index.last_full_sync) || '—'}</div>
          <div><span class="k">인덱스 파일</span><span class="mono small">{st.index.index_path}</span></div>
        </div>
        {#if st.index.config_error}
          <div class="banner err">config/patterns.toml 오류 (기본 규칙으로 동작 중): {st.index.config_error}</div>
        {/if}
      {/if}
      {#if st.sync.last}
        <div class="muted small">
          최근 {st.sync.last.mode === 'full' ? '전체' : '빠른'} 동기화: 파일 {st.sync.last.files_seen}개 확인, 추가 {st.sync.last.added} · 변경 {st.sync.last.updated} · 제거 {st.sync.last.removed} ({Math.round(st.sync.last.took_ms)}ms)
        </div>
        {#if st.sync.last.issues.length}
          <details>
            <summary class="small">읽지 못한 파일 {st.sync.last.issues.length}개</summary>
            <ul class="issues mono small">
              {#each st.sync.last.issues.slice(0, 50) as is}<li>{is.path}: {is.message}</li>{/each}
            </ul>
          </details>
        {/if}
      {/if}
      {#if st.sync.last_error}<div class="banner err">동기화 오류: {st.sync.last_error}</div>{/if}
      <div class="row">
        <button onclick={() => syncNow(false)} disabled={st.sync.running}>지금 동기화</button>
        <button onclick={() => syncNow(true)} disabled={st.sync.running}>전체 동기화</button>
        <button class="danger" onclick={rebuild} disabled={st.sync.running}>인덱스 재구축</button>
        {#if st.sync.running}<span class="muted small">동기화 중…</span>{/if}
      </div>
      <div class="muted small">5분마다 바뀐 폴더만, 30분마다 전체를 자동으로 확인합니다. 검색이 이상하면 재구축하세요.</div>
    </div>

    <div class="panel block">
      <h3>기존 조치이력 가져오기 (CSV)</h3>
      <p class="muted small">
        엑셀에서 <b>다른 이름으로 저장 → CSV</b> 한 파일. 첫 줄은 열 이름(장비, 호기, 에러코드, 증상, 원인, 조치, 날짜, 작성자 …).
        인코딩(UTF-8/CP949)과 구분자는 자동으로 알아냅니다. 같은 파일을 다시 가져와도 중복은 건너뜁니다.
      </p>
      <div class="cols">
        <label class="field">
          <span class="lbl">CSV 파일 경로</span>
          <div class="row">
            <input class="mono" bind:value={csvPath} oninput={() => (report = null)} placeholder={'예: C:\\Users\\me\\Desktop\\조치이력.csv'} />
            {#if isTauri}<button type="button" onclick={browseCsv}>찾아보기…</button>{/if}
          </div>
        </label>
        <label class="field">
          <span class="lbl">기종 열이 비었을 때 기본 기종</span>
          <input list="dl-set-models" bind:value={defaultModel} oninput={() => (report = null)} placeholder="예: WB-A100" />
        </label>
      </div>
      <div class="row">
        <button onclick={() => runImport(true)} disabled={importing}>미리 보기</button>
        <button class="primary" onclick={() => runImport(false)} disabled={importing || !report || !report.dry_run}>
          가져오기 실행
        </button>
        {#if importing}<span class="muted small">처리 중…</span>{/if}
        <span class="muted small">미리 보기로 확인한 뒤 실행할 수 있습니다.</span>
      </div>

      {#if report}
        <div class="report">
          <div class="row wrap">
            <b>{report.dry_run ? '미리 보기' : '가져오기 완료'}</b>
            <span class="muted">· 인코딩 {report.encoding} · 구분자 {report.delimiter}</span>
          </div>
          <div class="row wrap">
            <span>전체 {report.total_rows}줄</span>
            <span class="ok">{report.dry_run ? '가져올 수 있음' : '가져옴'} {report.imported}</span>
            <span class="muted">중복 건너뜀 {report.skipped_duplicate}</span>
            {#if report.failed.length}<span class="bad">실패 {report.failed.length}</span>{/if}
          </div>
          <div class="small">
            <span class="muted">열 연결:</span>
            {#each report.mapping as [col, field]}<span class="map">{col} → {field}</span>{/each}
            {#if report.unmapped.length}<span class="muted">· 무시한 열: {joinList(report.unmapped)}</span>{/if}
          </div>
          {#if report.failed.length}
            <ul class="issues small">
              {#each report.failed.slice(0, 30) as f}<li>{f.row}행: {f.message}</li>{/each}
              {#if report.failed.length > 30}<li class="muted">… 외 {report.failed.length - 30}건</li>{/if}
            </ul>
          {/if}
          {#if report.preview.length}
            <table>
              <thead><tr><th>행</th><th>날짜</th><th>기종</th><th>호기</th><th>코드</th><th>증상</th><th>조치</th><th>상태</th></tr></thead>
              <tbody>
                {#each report.preview as r}
                  <tr>
                    <td>{r.row}</td>
                    <td class="nowrap">{(r.created_at ?? '').slice(0, 10)}</td>
                    <td>{r.draft.equip_model}</td>
                    <td>{r.draft.equip_unit}</td>
                    <td class="mono">{joinList(r.draft.error_codes)}</td>
                    <td class="clip">{r.draft.symptom}</td>
                    <td class="clip">{r.draft.action}</td>
                    <td class="nowrap">{STATUS_LABEL[r.draft.status]}</td>
                  </tr>
                {/each}
              </tbody>
            </table>
          {/if}
        </div>
      {/if}
    </div>
  {/if}

  <div class="muted small about">
    TDFix {st?.version ?? ''} · 로컬 데이터 {st?.local_dir ?? ''}
    {#if !isTauri}· 브라우저 개발 모드{/if}
  </div>
</section>

<datalist id="dl-set-models">{#each app.recent.models as m}<option value={m}></option>{/each}</datalist>

<style>
  .settings {
    display: flex;
    flex-direction: column;
    gap: 10px;
    height: 100%;
    overflow: auto;
    padding-bottom: 16px;
    max-width: 980px;
  }
  h2 {
    margin: 0;
    font-size: 17px;
  }
  h3 {
    margin: 0 0 8px;
    font-size: 13px;
    color: var(--ink-2);
  }
  .block {
    padding: 14px 16px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .block p {
    margin: 0;
  }
  .form {
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .cols {
    display: grid;
    grid-template-columns: 2fr 1fr;
    gap: 12px;
  }
  .facts {
    display: flex;
    flex-direction: column;
    gap: 2px;
    font-size: 13px;
  }
  .k {
    display: inline-block;
    width: 96px;
    color: var(--ink-3);
  }
  .wrap {
    flex-wrap: wrap;
  }
  .report {
    border-top: 1px solid var(--line);
    padding-top: 10px;
    display: flex;
    flex-direction: column;
    gap: 6px;
  }
  .ok {
    color: var(--ok);
    font-weight: 600;
  }
  .bad {
    color: var(--err);
    font-weight: 600;
  }
  .map {
    display: inline-block;
    margin: 0 6px 2px 0;
    padding: 0 6px;
    background: #f0f2f5;
    border-radius: 4px;
  }
  .issues {
    margin: 0;
    padding-left: 18px;
    max-height: 160px;
    overflow: auto;
    color: var(--err);
  }
  table {
    border-collapse: collapse;
    width: 100%;
    font-size: 12.5px;
    table-layout: fixed;
  }
  th,
  td {
    border-bottom: 1px solid var(--line);
    padding: 4px 6px;
    text-align: left;
    vertical-align: top;
  }
  th {
    color: var(--ink-3);
    font-weight: 600;
  }
  th:nth-child(1) {
    width: 40px;
  }
  th:nth-child(2) {
    width: 88px;
  }
  th:nth-child(8) {
    width: 70px;
  }
  .clip {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .nowrap {
    white-space: nowrap;
  }
  .about {
    padding: 4px 2px;
  }
</style>
