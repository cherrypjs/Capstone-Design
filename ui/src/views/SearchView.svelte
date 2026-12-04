<script lang="ts">
  // 메인 화면: 붙여넣기 → 바로 검색 → 유사 케이스 목록. 앱을 켜면 커서가 붙여넣기 칸에.
  import { onMount, tick } from 'svelte';
  import { api } from '../lib/api';
  import { app, draftFromSearch, go, search } from '../lib/state.svelte';
  import { STATUS_LABEL, day, minutes } from '../lib/format';
  import ScoreBadge from '../components/ScoreBadge.svelte';
  import CodeText from '../components/CodeText.svelte';
  import type { ApiError } from '../lib/types';

  let box: HTMLTextAreaElement | undefined = $state();
  let list: HTMLDivElement | undefined = $state();
  let timer: ReturnType<typeof setTimeout> | undefined;
  let seq = 0;

  async function run() {
    const my = ++seq;
    search.loading = true;
    try {
      const r = await api.search({
        text: search.text,
        equip_model: search.model,
        equip_unit: search.unit,
        only_model: search.onlyModel,
      });
      if (my !== seq) return; // 더 최근 검색이 있으면 버림
      search.resp = r;
      search.error = '';
      search.selected = r.hits.length ? 0 : -1;
    } catch (e) {
      if (my !== seq) return;
      search.error = (e as ApiError).message;
    } finally {
      if (my === seq) search.loading = false;
    }
  }

  function schedule(delay = 250) {
    clearTimeout(timer);
    timer = setTimeout(run, delay);
  }

  function onPaste() {
    // 붙여넣으면 바로 검색
    setTimeout(() => run(), 0);
  }

  function clear() {
    search.text = '';
    search.resp = null;
    search.selected = -1;
    run();
    box?.focus();
  }

  async function newFromSearch() {
    go({ name: 'edit', prefill: await draftFromSearch() });
  }

  function open(i: number) {
    const h = search.resp?.hits[i];
    if (h) go({ name: 'case', id: h.id });
  }

  async function move(d: number) {
    const n = search.resp?.hits.length ?? 0;
    if (!n) return;
    search.selected = Math.max(0, Math.min(n - 1, search.selected + d));
    await tick();
    list?.querySelector('.result.sel')?.scrollIntoView({ block: 'nearest' });
  }

  function onKey(e: KeyboardEvent) {
    if (app.route.name !== 'search') return;
    const el = e.target as HTMLElement;
    const inBox = e.target === box;
    // 검색 칸(붙여넣기·기종·호기) 안에서는 Ctrl+↑↓·Ctrl+Enter, 밖에서는 ↑↓·Enter 로 결과 이동
    const inQuery = !!el?.closest?.('.query');
    if (!inQuery && el?.closest?.('input, textarea, select')) return;
    const ok = !inQuery || e.ctrlKey || e.metaKey;
    if (e.key === 'ArrowDown' && ok) {
      e.preventDefault();
      move(1);
    } else if (e.key === 'ArrowUp' && ok) {
      e.preventDefault();
      move(-1);
    } else if (e.key === 'Enter' && ok && search.selected >= 0) {
      e.preventDefault();
      open(search.selected);
    } else if (e.key === 'Escape' && inBox && search.text) {
      e.preventDefault();
      clear();
    }
  }

  onMount(() => {
    box?.focus();
    if (!search.resp) run();
    // 상세 화면에서 돌아오면 같은 결과 유지, 커서는 붙여넣기 칸으로
  });

  // 동기화로 케이스가 바뀌면 결과 새로 고침
  let lastGen = -1;
  $effect(() => {
    const g = app.status?.sync.generation ?? 0;
    if (lastGen >= 0 && g !== lastGen) run();
    lastGen = g;
  });

  const resp = $derived(search.resp);
  const lineCount = $derived(search.text.split('\n').filter((l) => l.trim()).length);
</script>

<svelte:window onkeydown={onKey} />

<section class="search">
  <div class="query panel">
    <textarea
      bind:this={box}
      bind:value={search.text}
      oninput={() => schedule()}
      onpaste={onPaste}
      class="mono"
      rows={Math.min(10, Math.max(3, lineCount + 1))}
      placeholder="알람 메시지나 로그를 붙여넣으세요 (Ctrl+V) · 증상을 직접 입력해도 됩니다 (예: 진공 센서 이상)"
      spellcheck="false"
    ></textarea>
    <div class="filters">
      <label class="field">
        <span class="lbl">장비 기종</span>
        <input list="dl-models" bind:value={search.model} oninput={() => schedule(350)} placeholder="전체" />
      </label>
      <label class="field">
        <span class="lbl">호기</span>
        <input list="dl-units" bind:value={search.unit} oninput={() => schedule(350)} placeholder="-" />
      </label>
      <label class="check" title="체크하면 이 기종 케이스만 보여줍니다. 끄면 같은 기종에 점수만 더합니다.">
        <input type="checkbox" bind:checked={search.onlyModel} onchange={() => run()} disabled={!search.model.trim()} />
        이 기종만
      </label>
      <button class="ghost small" onclick={clear} disabled={!search.text && !search.resp?.hits.length} title="Esc">지우기</button>
    </div>
  </div>

  <div class="summary row">
    {#if search.error}
      <span class="banner err">{search.error}</span>
    {:else if resp}
      {#if resp.mode === 'recent'}
        <span class="muted">최근 등록·수정된 케이스 {resp.hits.length}건</span>
      {:else}
        {#if resp.codes.length}
          <span class="muted">추출한 코드</span>
          {#each resp.codes as c}<span class="chip hit">{c}</span>{/each}
          <span class="dot">·</span>
        {/if}
        {#if resp.line_count}
          <span class="muted">로그 {resp.line_count}줄</span><span class="dot">·</span>
        {/if}
        <span class="muted">결과 {resp.hits.length}건 · {resp.took_ms}ms</span>
      {/if}
    {/if}
    {#if search.loading}<span class="muted small">검색 중…</span>{/if}
    <span class="spacer"></span>
    {#if search.text.trim()}
      <button class="primary" onclick={newFromSearch} title="검색창 내용(로그·코드·장비)을 채운 새 케이스">
        이 내용으로 새 케이스 등록
      </button>
    {/if}
  </div>

  <div class="results" bind:this={list}>
    {#if resp && resp.hits.length === 0}
      <div class="empty panel">
        {#if resp.mode === 'recent'}
          <p>아직 등록된 케이스가 없습니다.</p>
          <p class="muted">설정에서 기존 조치이력 CSV 를 가져오거나, 조치 후 새 케이스를 등록하세요.</p>
        {:else}
          <p>비슷한 케이스를 찾지 못했습니다.</p>
          <p class="muted">조치가 끝나면 <b>이 내용으로 새 케이스 등록</b>을 눌러 남겨 주세요. 다음 사람이 바로 찾습니다.</p>
        {/if}
      </div>
    {/if}
    {#each resp?.hits ?? [] as h, i (h.id)}
      <div
        class="result panel"
        class:sel={i === search.selected}
        role="button"
        tabindex="-1"
        onclick={() => open(i)}
        onkeydown={(e) => e.key === 'Enter' && open(i)}
        onmouseenter={() => (search.selected = i)}
      >
        {#if resp?.mode === 'search'}<ScoreBadge score={h.score} />{/if}
        <div class="body">
          <div class="meta row">
            <b>{h.equip_model}</b>
            {#if h.equip_unit}<span>{h.equip_unit}</span>{/if}
            {#each h.error_codes as c}<span class="chip" class:hit={h.matched_codes.includes(c)}>{c}</span>{/each}
            {#if h.status !== 'resolved'}<span class="badge {h.status}">{STATUS_LABEL[h.status]}</span>{/if}
            <span class="spacer"></span>
            {#if h.downtime_min !== null}<span class="muted small">다운타임 {minutes(h.downtime_min)}</span>{/if}
            <span class="muted small">{day(h.created_at)} · {h.author}</span>
          </div>
          {#if h.symptom}<div class="symptom"><span class="k">증상</span>{h.symptom}</div>{/if}
          {#if h.cause}<div class="cause"><span class="k">원인</span>{h.cause}</div>{/if}
          <div class="action"><span class="k">조치</span>{h.action}</div>
          {#if h.matched_lines.length}
            <div class="lines mono">
              {#each h.matched_lines as l}<div><CodeText text={l} codes={h.matched_codes} /></div>{/each}
            </div>
          {/if}
          {#if h.reasons.length && resp?.mode === 'search'}
            <div class="reasons small muted">{h.reasons.join(' · ')}</div>
          {/if}
        </div>
      </div>
    {/each}
  </div>
</section>

<datalist id="dl-models">
  {#each app.recent.models as m}<option value={m}></option>{/each}
</datalist>
<datalist id="dl-units">
  {#each app.recent.units as u}<option value={u}></option>{/each}
</datalist>

<style>
  .search {
    display: flex;
    flex-direction: column;
    gap: 10px;
    height: 100%;
    min-height: 0;
  }
  .query {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    padding: 12px;
  }
  .query textarea {
    flex: 1;
    min-height: 74px;
    border-color: var(--line-2);
  }
  .filters {
    width: 300px;
    flex: none;
    display: grid;
    grid-template-columns: 1.3fr 1fr;
    gap: 6px 8px;
    align-items: center;
  }
  .check {
    display: flex;
    gap: 6px;
    align-items: center;
    font-size: 13px;
    color: var(--ink-2);
  }
  .summary {
    min-height: 34px;
    flex-wrap: wrap;
    padding: 0 2px;
  }
  .dot {
    color: var(--line-2);
  }
  .results {
    flex: 1;
    min-height: 0;
    overflow: auto;
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-bottom: 12px;
  }
  .result {
    display: flex;
    gap: 14px;
    padding: 12px 14px;
    cursor: pointer;
    transition: border-color 0.1s;
  }
  .result.sel {
    border-color: var(--accent);
    box-shadow: 0 0 0 1px var(--accent);
  }
  .body {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 3px;
  }
  .meta {
    flex-wrap: wrap;
    gap: 6px;
  }
  .k {
    display: inline-block;
    width: 34px;
    color: var(--ink-3);
    font-size: 12px;
  }
  .symptom,
  .cause {
    color: var(--ink-2);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .action {
    font-weight: 600;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .lines {
    margin-top: 4px;
    background: var(--mark-line);
    border-left: 3px solid #e0b400;
    padding: 3px 8px;
    border-radius: 0 4px 4px 0;
    overflow: hidden;
    white-space: pre;
    text-overflow: ellipsis;
  }
  .reasons {
    margin-top: 2px;
  }
  .empty {
    padding: 28px;
    text-align: center;
  }
  .empty p {
    margin: 4px 0;
  }
</style>
