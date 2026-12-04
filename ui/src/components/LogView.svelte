<script lang="ts">
  // 로그 원문: 줄 번호 + 검색 로그와 겹치는 줄 강조 + 코드 강조
  import CodeText from './CodeText.svelte';

  let { raw, highlight = [], codes = [] }: { raw: string; highlight?: number[]; codes?: string[] } = $props();
  const lines = $derived(raw ? raw.split('\n') : []);
  const hl = $derived(new Set(highlight));
</script>

{#if lines.length}
  <div class="log mono">
    {#each lines as line, i}
      <div class="ln" class:hit={hl.has(i)}>
        <span class="no">{i + 1}</span><span class="tx"><CodeText text={line} {codes} /></span>
      </div>
    {/each}
  </div>
{:else}
  <div class="muted small">(로그 원문 없음)</div>
{/if}

<style>
  .log {
    background: #fbfbfc;
    border: 1px solid var(--line);
    border-radius: 6px;
    padding: 6px 0;
    max-height: 360px;
    overflow: auto;
    white-space: pre;
  }
  .ln {
    display: flex;
    padding: 0 10px 0 0;
  }
  .ln.hit {
    background: var(--mark-line);
    box-shadow: inset 3px 0 0 #e0b400;
  }
  .no {
    width: 3.2em;
    flex: none;
    text-align: right;
    padding-right: 10px;
    color: #a0a6ae;
    user-select: none;
  }
  .tx {
    flex: 1;
  }
</style>
