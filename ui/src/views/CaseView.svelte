<script lang="ts">
  // 케이스 상세: 전체 필드, 로그 원문(검색 로그와 겹치는 줄 강조), 도움됨, 수정·삭제, 유사 케이스 3건
  import { api } from '../lib/api';
  import { app, go, search, toast } from '../lib/state.svelte';
  import { STATUS_LABEL, dateTime, minutes } from '../lib/format';
  import LogView from '../components/LogView.svelte';
  import ScoreBadge from '../components/ScoreBadge.svelte';
  import type { ApiError, CaseDetail, SearchHit } from '../lib/types';

  let { id }: { id: string } = $props();

  let detail = $state<CaseDetail | null>(null);
  let similar: SearchHit[] = $state([]);
  let error = $state('');
  let busy = $state(false);

  async function load(caseId: string) {
    detail = null;
    error = '';
    similar = [];
    try {
      detail = await api.getCase(caseId, search.text || undefined);
      api.similar(caseId, 3).then((s) => (similar = s)).catch(() => {});
    } catch (e) {
      error = (e as ApiError).message;
    }
  }

  $effect(() => {
    load(id);
  });

  const c = $derived(detail?.case);
  const helped = $derived(search.helped.includes(id));
  const queryCodes = $derived(search.resp?.codes ?? []);

  async function helpful() {
    if (!c || helped) return;
    busy = true;
    try {
      const r = await api.markHelpful(c.id, queryCodes);
      if (detail) detail.helpful = r.helpful;
      search.helped.push(c.id);
      toast('도움됨으로 표시했습니다. 다음 검색 순위에 반영됩니다.');
    } catch (e) {
      toast((e as ApiError).message, 'err');
    } finally {
      busy = false;
    }
  }

  async function toggleDelete() {
    if (!c) return;
    const del = !c.deleted;
    if (del && !confirm('이 케이스를 삭제할까요?\n(파일은 남고 검색에서만 빠집니다. 나중에 복구할 수 있습니다.)')) return;
    busy = true;
    try {
      const saved = del ? await api.deleteCase(c.id, c.rev) : await api.restoreCase(c.id, c.rev);
      if (detail) detail.case = saved;
      toast(del ? '삭제했습니다.' : '복구했습니다.');
      if (del) {
        search.resp = null;
        go({ name: 'search' });
      }
    } catch (e) {
      const err = e as ApiError;
      toast(err.kind === 'conflict' ? '다른 사람이 먼저 수정했습니다. 새로 불러옵니다.' : err.message, 'err');
      if (err.kind === 'conflict') load(id);
    } finally {
      busy = false;
    }
  }

  function onKey(e: KeyboardEvent) {
    if (app.route.name !== 'case') return;
    const typing = (e.target as HTMLElement)?.closest?.('input, textarea, select');
    if (e.key === 'Escape' || (e.key === 'Backspace' && !typing)) {
      e.preventDefault();
      go({ name: 'search' });
    } else if (e.key === 'e' && !typing && c) {
      e.preventDefault();
      go({ name: 'edit', id: c.id });
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<section class="case">
  <div class="top row">
    <button class="ghost" onclick={() => go({ name: 'search' })} title="Esc">← 검색으로</button>
    <span class="spacer"></span>
    {#if c}
      <button onclick={helpful} disabled={busy || helped || c.deleted} title="이 케이스가 문제 해결에 도움이 됐으면 눌러 주세요">
        {helped ? '✓ 도움됨' : '👍 도움됨'} <span class="muted">{detail?.helpful ?? 0}</span>
      </button>
      <button onclick={() => go({ name: 'edit', id: c.id })} disabled={busy} title="E">수정</button>
      <button class="danger" onclick={toggleDelete} disabled={busy}>{c.deleted ? '복구' : '삭제'}</button>
    {/if}
  </div>

  {#if error}
    <div class="banner err">{error}</div>
  {:else if !c}
    <div class="muted">불러오는 중…</div>
  {:else}
    {#if detail?.from_cache}
      <div class="banner warn">공유폴더에 연결할 수 없어 이 PC에 저장된 사본을 보여 줍니다. 최신 내용이 아닐 수 있습니다.</div>
    {/if}
    {#if c.deleted}
      <div class="banner err">삭제된 케이스입니다. 검색 결과에 나오지 않습니다.</div>
    {/if}

    <div class="head panel">
      <div class="row wrap">
        <h2>{c.equip_model}</h2>
        {#if c.equip_unit}<span class="unit">{c.equip_unit}</span>{/if}
        {#if c.process}<span class="muted">· {c.process}</span>{/if}
        <span class="badge {c.status}">{STATUS_LABEL[c.status]}</span>
        <span class="spacer"></span>
        {#each c.error_codes as code}<span class="chip" class:hit={queryCodes.includes(code)}>{code}</span>{/each}
      </div>
      <div class="muted small">
        등록 {dateTime(c.created_at)} · {c.author}
        {#if c.rev > 1}
          · 수정 {dateTime(c.updated_at)}{c.updated_by ? ` · ${c.updated_by}` : ''} (버전 {c.rev}){/if}
      </div>
    </div>

    <div class="grid">
      <div class="panel block">
        <h3>증상</h3>
        <p>{c.symptom || '—'}</p>
        <h3>원인</h3>
        <p>{c.cause || '—'}</p>
      </div>
      <div class="panel block action">
        <h3>조치</h3>
        <p class="act">{c.action}</p>
        <div class="facts">
          <div><span class="k">다운타임</span>{c.downtime_min !== null ? minutes(c.downtime_min) : '—'}</div>
          <div><span class="k">교체 부품</span>{c.parts.length ? c.parts.join(', ') : '—'}</div>
          {#if c.tags.length}
            <div><span class="k">태그</span>{#each c.tags as t}<span class="chip tag">{t}</span>{/each}</div>
          {/if}
        </div>
      </div>
    </div>

    <div class="panel block">
      <div class="row">
        <h3>로그 원문</h3>
        {#if detail?.highlight_lines.length}
          <span class="small muted">· 검색한 로그와 같은 줄 {detail.highlight_lines.length}개 강조</span>
        {/if}
      </div>
      <LogView raw={c.raw_log} highlight={detail?.highlight_lines ?? []} codes={c.error_codes} />
    </div>

    {#if similar.length}
      <div class="panel block">
        <h3>유사 케이스</h3>
        {#each similar as s (s.id)}
          <div class="sim" role="button" tabindex="0" onclick={() => go({ name: 'case', id: s.id })} onkeydown={(e) => e.key === 'Enter' && go({ name: 'case', id: s.id })}>
            <ScoreBadge score={s.score} />
            <div class="sim-body">
              <div class="row small">
                <b>{s.equip_model}</b>
                {s.equip_unit}
                {#each s.error_codes as code}<span class="chip">{code}</span>{/each}
                <span class="spacer"></span><span class="muted">{dateTime(s.created_at)}</span>
              </div>
              <div class="ellipsis">{s.symptom}</div>
              <div class="ellipsis"><b>{s.action}</b></div>
            </div>
          </div>
        {/each}
      </div>
    {/if}
  {/if}
</section>

<style>
  .case {
    display: flex;
    flex-direction: column;
    gap: 10px;
    overflow: auto;
    height: 100%;
    padding-bottom: 16px;
  }
  .wrap {
    flex-wrap: wrap;
  }
  h2 {
    margin: 0;
    font-size: 20px;
  }
  h3 {
    margin: 0 0 6px;
    font-size: 12.5px;
    color: var(--ink-3);
    font-weight: 600;
  }
  .unit {
    font-size: 16px;
    font-weight: 600;
  }
  .head {
    padding: 12px 16px;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }
  .block {
    padding: 12px 16px;
  }
  .block p {
    margin: 0 0 12px;
    white-space: pre-wrap;
  }
  .action {
    border-color: #c7d6fb;
    background: #fbfcff;
  }
  .act {
    font-size: 15px;
    font-weight: 600;
  }
  .facts {
    display: flex;
    flex-direction: column;
    gap: 3px;
    font-size: 13px;
  }
  .k {
    display: inline-block;
    width: 72px;
    color: var(--ink-3);
  }
  .chip.tag {
    font-family: inherit;
    margin-right: 4px;
  }
  .sim {
    display: flex;
    gap: 12px;
    padding: 8px 6px;
    border-top: 1px solid var(--line);
    cursor: pointer;
  }
  .sim:hover {
    background: #f7f8fa;
  }
  .sim-body {
    flex: 1;
    min-width: 0;
  }
  .ellipsis {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }
</style>
