<script lang="ts">
  // 앱 틀: 머리줄(검색·새 케이스·설정), 화면 전환, 아래 상태 표시줄(케이스 수·마지막 동기화·연결 상태), 알림
  import { onMount } from 'svelte';
  import { app, draftFromSearch, go, refreshRecent, refreshStatus } from './lib/state.svelte';
  import { shortTime } from './lib/format';
  import SearchView from './views/SearchView.svelte';
  import CaseView from './views/CaseView.svelte';
  import EditView from './views/EditView.svelte';
  import SettingsView from './views/SettingsView.svelte';

  let ready = $state(false);
  let lastGen = -1;

  onMount(() => {
    (async () => {
      await refreshStatus();
      if (!app.status?.configured) app.route = { name: 'settings' };
      else refreshRecent();
      ready = true;
    })();
    // 동기화는 백그라운드 스레드가 함. 화면은 상태만 주기적으로 읽음 (동기화 중이거나 아직 한 번도 안 했으면 1초, 평소 5초).
    let stop = false;
    let timer: ReturnType<typeof setTimeout>;
    const poll = async () => {
      await refreshStatus();
      const st = app.status;
      const busy = !!st?.sync.running || (!!st?.configured && !st.index?.last_sync);
      if (!stop) timer = setTimeout(poll, busy ? 1000 : 5000);
    };
    timer = setTimeout(poll, 1000);
    return () => {
      stop = true;
      clearTimeout(timer);
    };
  });

  // 동기화로 새 케이스가 들어오면 자동완성 목록도 갱신
  $effect(() => {
    const g = app.status?.sync.generation ?? 0;
    if (lastGen >= 0 && g !== lastGen) refreshRecent();
    lastGen = g;
  });

  const configured = $derived(!!app.status?.configured);
  const st = $derived(app.status);

  async function newCase() {
    if (!configured) return;
    if (app.route.name === 'search') go({ name: 'edit', prefill: await draftFromSearch() });
    else if (app.route.name !== 'edit') go({ name: 'edit' });
  }

  function onKey(e: KeyboardEvent) {
    if ((e.ctrlKey || e.metaKey) && (e.key === 'n' || e.key === 'N')) {
      e.preventDefault();
      newCase();
    } else if ((e.ctrlKey || e.metaKey) && (e.key === 'f' || e.key === 'F' || e.key === 'k' || e.key === 'K')) {
      if (!configured) return;
      e.preventDefault();
      if (app.route.name !== 'search') go({ name: 'search' });
      else (document.querySelector('.search textarea') as HTMLTextAreaElement | null)?.focus();
    }
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="shell">
  <header class="row">
    <button class="brand ghost" onclick={() => configured && go({ name: 'search' })} title="검색 (Ctrl+F)">
      <span class="logo">TD</span><b>TDFix</b><span class="muted small">조치이력 검색</span>
    </button>
    <span class="spacer"></span>
    {#if configured}
      <button class:active={app.route.name === 'search'} onclick={() => go({ name: 'search' })}>검색</button>
      <button class:active={app.route.name === 'edit' && !app.route.id} onclick={newCase} title="Ctrl+N">+ 새 케이스</button>
    {/if}
    <button class:active={app.route.name === 'settings'} onclick={() => go({ name: 'settings' })}>설정</button>
  </header>

  <main>
    {#if !ready}
      <div class="muted pad">시작하는 중…</div>
    {:else if app.route.name === 'settings' || !configured}
      <SettingsView />
    {:else if app.route.name === 'search'}
      <SearchView />
    {:else if app.route.name === 'case'}
      {#key app.route.id}<CaseView id={app.route.id} />{/key}
    {:else if app.route.name === 'edit'}
      {#key app.route}<EditView id={app.route.id} prefill={app.route.prefill} />{/key}
    {/if}
  </main>

  <footer class="row small">
    {#if !st}
      <span class="dot err"></span><span>백엔드 연결 안 됨</span>
    {:else if !st.configured}
      <span class="dot warn"></span><span>설정 필요</span>
    {:else}
      {#if st.offline}
        <span class="dot err"></span><span class="err-text" title={st.offline}>공유폴더 연결 끊김 · 검색만 가능</span>
      {:else if st.open_error}
        <span class="dot err"></span><span class="err-text" title={st.open_error}>열기 오류</span>
      {:else}
        <span class="dot ok"></span><span>공유폴더 연결됨</span>
      {/if}
      <span class="sep">|</span>
      <span>케이스 {st.index?.cases.toLocaleString() ?? '-'}건</span>
      <span class="sep">|</span>
      <span>
        {#if st.sync.running}동기화 중…{:else}마지막 동기화 {shortTime(st.index?.last_sync)}{/if}
      </span>
      {#if st.sync.last_error}
        <span class="sep">|</span><span class="err-text" title={st.sync.last_error}>동기화 오류</span>
      {/if}
      {#if st.index?.config_error}
        <span class="sep">|</span><span class="err-text" title={st.index.config_error}>패턴 설정 오류</span>
      {/if}
      <span class="spacer"></span>
      <span class="muted">{st.settings.user_name}</span>
      <span class="sep">|</span>
      <span class="muted mono" title={st.settings.share_root}>{st.settings.share_root}</span>
    {/if}
  </footer>

  {#if app.toast}
    <div class="toast {app.toast.kind}" role="status">{app.toast.text}</div>
  {/if}
</div>

<style>
  .shell {
    height: 100%;
    display: flex;
    flex-direction: column;
  }
  header {
    flex: none;
    padding: 6px 14px;
    background: var(--panel);
    border-bottom: 1px solid var(--line);
    gap: 6px;
  }
  header button.active {
    background: var(--accent-soft);
    border-color: #b9cbf9;
    color: #1e3a8a;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 6px;
  }
  .logo {
    display: inline-grid;
    place-items: center;
    width: 24px;
    height: 24px;
    border-radius: 6px;
    background: var(--accent);
    color: #fff;
    font-size: 11px;
    font-weight: 800;
    letter-spacing: -0.5px;
  }
  main {
    flex: 1;
    min-height: 0;
    padding: 12px 14px 0;
    overflow: hidden;
  }
  .pad {
    padding: 20px;
  }
  footer {
    flex: none;
    padding: 4px 14px;
    border-top: 1px solid var(--line);
    background: var(--panel);
    color: var(--ink-2);
    gap: 6px;
    white-space: nowrap;
    overflow: hidden;
  }
  footer .mono {
    overflow: hidden;
    text-overflow: ellipsis;
    max-width: 360px;
  }
  .sep {
    color: var(--line-2);
  }
  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    display: inline-block;
  }
  .dot.ok {
    background: var(--ok);
  }
  .dot.warn {
    background: #e59a1a;
  }
  .dot.err {
    background: var(--err);
  }
  .err-text {
    color: var(--err);
  }
  .toast {
    position: fixed;
    left: 50%;
    bottom: 40px;
    transform: translateX(-50%);
    padding: 9px 16px;
    border-radius: 8px;
    background: #1f2937;
    color: #fff;
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.18);
    max-width: 70vw;
    z-index: 10;
  }
  .toast.err {
    background: var(--err);
  }
</style>
