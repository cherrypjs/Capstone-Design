<script lang="ts">
  // 등록·수정. 검색창 내용(로그·추출 코드·장비)이 자동으로 채워져 1분 안에 등록 끝내는 게 목표.
  // 필수: 장비 기종, 조치, (증상 또는 로그). 저장 직전 rev 확인 → 다른 사람이 먼저 고쳤으면 비교 화면.
  import { onMount, tick } from 'svelte';
  import { api } from '../lib/api';
  import { app, go, refreshRecent, search, toast } from '../lib/state.svelte';
  import { STATUS_LABEL, dateTime, joinList, splitList } from '../lib/format';
  import { emptyDraft } from '../lib/types';
  import type { ApiError, Case, CaseDraft, Status } from '../lib/types';

  let { id, prefill }: { id?: string; prefill?: Partial<CaseDraft> } = $props();

  type Form = {
    equip_model: string;
    equip_unit: string;
    process: string;
    codes: string;
    symptom: string;
    raw_log: string;
    cause: string;
    action: string;
    parts: string;
    downtime: string;
    status: Status;
    tags: string;
  };

  function toForm(d: CaseDraft): Form {
    return {
      equip_model: d.equip_model,
      equip_unit: d.equip_unit,
      process: d.process,
      codes: joinList(d.error_codes),
      symptom: d.symptom,
      raw_log: d.raw_log,
      cause: d.cause,
      action: d.action,
      parts: joinList(d.parts),
      downtime: d.downtime_min === null || d.downtime_min === undefined ? '' : String(d.downtime_min),
      status: d.status,
      tags: joinList(d.tags),
    };
  }

  function toDraft(f: Form): CaseDraft {
    const n = parseInt(f.downtime.replace(/[^\d]/g, ''), 10);
    return {
      equip_model: f.equip_model,
      equip_unit: f.equip_unit,
      process: f.process,
      error_codes: splitList(f.codes),
      symptom: f.symptom,
      raw_log: f.raw_log,
      cause: f.cause,
      action: f.action,
      parts: splitList(f.parts),
      downtime_min: Number.isFinite(n) ? n : null,
      status: f.status,
      tags: splitList(f.tags),
    };
  }

  let form: Form = $state(toForm(emptyDraft()));
  let initial = $state('');
  let baseRev = $state(0);
  let original = $state<Case | null>(null);
  let loading = $state(true);
  let saving = $state(false);
  let errors: Record<string, string> = $state({});
  let conflict = $state<Case | null>(null);
  let codesTouched = $state(false);
  let extracted: string[] = $state([]);
  let formEl: HTMLFormElement | undefined = $state();

  onMount(async () => {
    if (id) {
      try {
        const d = await api.getCase(id);
        original = d.case;
        baseRev = d.case.rev;
        form = toForm(d.case);
        codesTouched = true; // 기존 케이스는 사람이 확인한 코드 유지
      } catch (e) {
        toast((e as ApiError).message, 'err');
        go({ name: 'search' });
        return;
      }
    } else {
      form = toForm({ ...emptyDraft(), ...prefill });
      codesTouched = !!prefill?.error_codes?.length;
      if (!form.equip_model && app.recent.models.length === 0) refreshRecent();
    }
    initial = JSON.stringify(form);
    loading = false;
    await tick();
    // 비어 있는 첫 필수 칸으로 커서
    const first = !form.equip_model ? 'equip_model' : !form.symptom && !form.raw_log ? 'symptom' : 'action';
    (formEl?.querySelector(`[name="${first}"]`) as HTMLElement | null)?.focus();
  });

  $effect(() => {
    app.dirty = !loading && JSON.stringify(form) !== initial;
  });

  // 로그·증상이 바뀌면 코드 자동 추출 (사람이 코드 칸을 직접 고치기 전까지)
  let exTimer: ReturnType<typeof setTimeout> | undefined;
  $effect(() => {
    const text = `${form.symptom}\n${form.raw_log}`;
    clearTimeout(exTimer);
    exTimer = setTimeout(async () => {
      try {
        const a = await api.analyze(text);
        extracted = a.codes;
        if (!codesTouched) form.codes = joinList(a.codes);
      } catch {
        /* 무시 */
      }
    }, 300);
  });

  async function save(overrideRev?: number) {
    errors = {};
    saving = true;
    const draft = toDraft(form);
    try {
      const saved = id
        ? await api.updateCase(id, overrideRev ?? baseRev, draft)
        : await api.createCase(draft);
      app.dirty = false;
      conflict = null;
      toast(id ? '수정했습니다.' : '새 케이스를 등록했습니다.');
      refreshRecent();
      search.resp = null; // 돌아가면 다시 검색
      go({ name: 'case', id: saved.id });
    } catch (e) {
      const err = e as ApiError;
      if (err.kind === 'validation') {
        for (const fe of err.errors ?? []) errors[fe.field] = fe.message;
        await tick();
        (formEl?.querySelector('.invalid input, .invalid textarea') as HTMLElement | null)?.focus();
      } else if (err.kind === 'conflict' && err.current) {
        conflict = err.current;
      } else {
        toast(err.message, 'err');
      }
    } finally {
      saving = false;
    }
  }

  function cancel() {
    if (id) go({ name: 'case', id });
    else go({ name: 'search' });
  }

  function onKey(e: KeyboardEvent) {
    if (app.route.name !== 'edit') return;
    if ((e.ctrlKey || e.metaKey) && (e.key === 's' || e.key === 'Enter')) {
      e.preventDefault();
      if (!saving) save();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      if (conflict) conflict = null;
      else cancel();
    }
  }

  // ── 충돌 비교 ──
  const FIELDS: { key: keyof Form; label: string }[] = [
    { key: 'equip_model', label: '장비 기종' },
    { key: 'equip_unit', label: '호기' },
    { key: 'process', label: '공정' },
    { key: 'codes', label: '에러코드' },
    { key: 'symptom', label: '증상' },
    { key: 'cause', label: '원인' },
    { key: 'action', label: '조치' },
    { key: 'parts', label: '교체 부품' },
    { key: 'downtime', label: '다운타임(분)' },
    { key: 'status', label: '상태' },
    { key: 'tags', label: '태그' },
    { key: 'raw_log', label: '로그 원문' },
  ];
  const theirs = $derived(conflict ? toForm(conflict) : null);
  const diffs = $derived(theirs ? FIELDS.filter((f) => String(form[f.key]).trim() !== String(theirs[f.key]).trim()) : []);

  function useTheirs(k: keyof Form) {
    if (theirs) (form as Record<string, string>)[k] = theirs[k];
  }
  function restartFromLatest() {
    if (!conflict) return;
    form = toForm(conflict);
    baseRev = conflict.rev;
    original = conflict;
    initial = JSON.stringify(form);
    conflict = null;
  }
  function show(k: keyof Form, v: string) {
    if (k === 'status') return STATUS_LABEL[v as Status] ?? v;
    return v || '(비어 있음)';
  }
</script>

<svelte:window onkeydown={onKey} />

<section class="edit">
  <div class="top row">
    <button class="ghost" onclick={cancel} title="Esc">← 취소</button>
    <h2>{id ? '케이스 수정' : '새 케이스 등록'}</h2>
    {#if original}<span class="muted small">버전 {baseRev} · 등록 {dateTime(original.created_at)} {original.author}</span>{/if}
    <span class="spacer"></span>
    <span class="muted small"><kbd>Ctrl</kbd>+<kbd>S</kbd> 저장</span>
    <button class="primary" onclick={() => save()} disabled={saving || loading}>{saving ? '저장 중…' : '저장'}</button>
  </div>

  {#if conflict && theirs}
    <div class="conflict panel">
      <div class="row">
        <b>다른 사람이 먼저 수정했습니다</b>
        <span class="muted small">
          (내가 연 버전 {baseRev} → 현재 버전 {conflict.rev}, {dateTime(conflict.updated_at)}
          {conflict.updated_by || conflict.author})
        </span>
      </div>
      {#if diffs.length}
        <table>
          <thead><tr><th>항목</th><th>내 수정</th><th>최신 저장본</th><th></th></tr></thead>
          <tbody>
            {#each diffs as f}
              <tr>
                <td class="lbl">{f.label}</td>
                <td class="mine" class:mono={f.key === 'raw_log'}>{show(f.key, String(form[f.key]))}</td>
                <td class="theirs" class:mono={f.key === 'raw_log'}>{show(f.key, String(theirs[f.key]))}</td>
                <td><button class="small" onclick={() => useTheirs(f.key)}>← 최신 값 사용</button></td>
              </tr>
            {/each}
          </tbody>
        </table>
      {:else}
        <p class="muted">내용 차이는 없습니다.</p>
      {/if}
      <div class="row">
        <button class="primary" onclick={() => save(conflict!.rev)}>지금 화면 내용으로 저장 (최신 버전 위에)</button>
        <button onclick={restartFromLatest}>내 수정 버리고 최신 내용으로 다시 편집</button>
        <span class="spacer"></span>
        <button class="ghost" onclick={() => (conflict = null)}>닫기</button>
      </div>
    </div>
  {/if}

  {#if loading}
    <div class="muted">불러오는 중…</div>
  {:else}
    <form class="form panel" bind:this={formEl} onsubmit={(e) => { e.preventDefault(); save(); }}>
      <div class="cols3">
        <label class="field" class:invalid={errors.equip_model}>
          <span class="lbl req">장비 기종</span>
          <input name="equip_model" list="dl-edit-models" bind:value={form.equip_model} placeholder="예: WB-A100" autocomplete="off" />
          {#if errors.equip_model}<span class="field-err">{errors.equip_model}</span>{/if}
        </label>
        <label class="field">
          <span class="lbl">호기</span>
          <input name="equip_unit" list="dl-edit-units" bind:value={form.equip_unit} placeholder="예: 3호기" autocomplete="off" />
        </label>
        <label class="field">
          <span class="lbl">공정</span>
          <input name="process" list="dl-edit-proc" bind:value={form.process} placeholder="예: Wire Bond" autocomplete="off" />
        </label>
      </div>

      <label class="field">
        <span class="lbl">에러코드 <span class="muted small">(쉼표로 구분 · 로그에서 자동 추출)</span></span>
        <div class="row">
          <input name="codes" bind:value={form.codes} oninput={() => (codesTouched = true)} placeholder="예: E1023, ALM-102" class="mono" />
          {#if codesTouched && extracted.length && joinList(extracted) !== form.codes}
            <button type="button" class="small" onclick={() => { form.codes = joinList(extracted); codesTouched = false; }}>
              추출값 사용 ({joinList(extracted)})
            </button>
          {/if}
        </div>
      </label>

      <label class="field" class:invalid={errors.symptom}>
        <span class="lbl req">증상</span>
        <textarea name="symptom" rows="2" bind:value={form.symptom} placeholder="무슨 일이 있었는지 (로그 원문이 있으면 비워도 됨)"></textarea>
        {#if errors.symptom}<span class="field-err">{errors.symptom}</span>{/if}
      </label>

      <label class="field" class:invalid={errors.symptom}>
        <span class="lbl">로그 원문</span>
        <textarea name="raw_log" class="mono" rows="6" bind:value={form.raw_log} spellcheck="false" placeholder="알람 메시지·로그를 붙여넣기"></textarea>
      </label>

      <div class="cols2">
        <label class="field">
          <span class="lbl">원인</span>
          <textarea name="cause" rows="3" bind:value={form.cause} placeholder="알게 된 원인"></textarea>
        </label>
        <label class="field" class:invalid={errors.action}>
          <span class="lbl req">조치</span>
          <textarea name="action" rows="3" bind:value={form.action} placeholder="무엇을 해서 해결했는지"></textarea>
          {#if errors.action}<span class="field-err">{errors.action}</span>{/if}
        </label>
      </div>

      <div class="cols3">
        <label class="field">
          <span class="lbl">교체 부품 <span class="muted small">(쉼표 구분)</span></span>
          <input name="parts" bind:value={form.parts} placeholder="예: Capillary" />
        </label>
        <label class="field" class:invalid={errors.downtime_min}>
          <span class="lbl">다운타임(분)</span>
          <input name="downtime" bind:value={form.downtime} inputmode="numeric" placeholder="예: 45" />
          {#if errors.downtime_min}<span class="field-err">{errors.downtime_min}</span>{/if}
        </label>
        <label class="field">
          <span class="lbl">태그 <span class="muted small">(쉼표 구분)</span></span>
          <input name="tags" bind:value={form.tags} placeholder="예: 소모품, 재발주의" />
        </label>
      </div>

      <div class="row status">
        <span class="lbl">상태</span>
        {#each ['resolved', 'workaround', 'open'] as const as s}
          <label class="radio"><input type="radio" name="status" value={s} bind:group={form.status} /> {STATUS_LABEL[s]}</label>
        {/each}
      </div>
    </form>
  {/if}
</section>

<datalist id="dl-edit-models">{#each app.recent.models as m}<option value={m}></option>{/each}</datalist>
<datalist id="dl-edit-units">{#each app.recent.units as u}<option value={u}></option>{/each}</datalist>
<datalist id="dl-edit-proc">{#each app.recent.processes as p}<option value={p}></option>{/each}</datalist>

<style>
  .edit {
    display: flex;
    flex-direction: column;
    gap: 10px;
    height: 100%;
    overflow: auto;
    padding-bottom: 16px;
  }
  h2 {
    margin: 0;
    font-size: 17px;
  }
  .form {
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .cols2 {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 12px;
  }
  .cols3 {
    display: grid;
    grid-template-columns: 1.4fr 1fr 1fr;
    gap: 12px;
  }
  .status {
    gap: 16px;
  }
  .status .lbl {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--ink-2);
  }
  .radio {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .conflict {
    border-color: #f0b46a;
    background: #fffaf2;
    padding: 12px 14px;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  table {
    border-collapse: collapse;
    width: 100%;
    font-size: 13px;
  }
  th,
  td {
    border-bottom: 1px solid #f0dcc0;
    padding: 5px 8px;
    text-align: left;
    vertical-align: top;
  }
  th {
    color: var(--ink-3);
    font-weight: 600;
  }
  td.lbl {
    white-space: nowrap;
    color: var(--ink-2);
    width: 90px;
  }
  td.mine,
  td.theirs {
    white-space: pre-wrap;
    max-width: 380px;
    word-break: break-word;
  }
  td.theirs {
    background: #fff3df;
  }
</style>
