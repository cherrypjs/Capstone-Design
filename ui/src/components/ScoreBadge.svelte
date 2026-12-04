<script lang="ts">
  // 점수 배지. 마우스를 올리면 항목별 점수 (왜 이 순위인지)
  import { scoreClass, scoreTitle } from '../lib/format';
  import type { ScoreBreakdown } from '../lib/types';

  let { score }: { score: ScoreBreakdown } = $props();
  const parts = $derived([
    { k: '코드', v: score.code, max: 40, c: '#1d4ed8' },
    { k: '장비', v: score.equip, max: 15, c: '#7c3aed' },
    { k: '패턴', v: score.pattern, max: 25, c: '#0891b2' },
    { k: '본문', v: score.text, max: 15, c: '#059669' },
    { k: '도움', v: score.helpful, max: 5, c: '#d97706' },
  ]);
</script>

<div class="score {scoreClass(score.total)}" title={scoreTitle(score)}>
  <div class="num">{Math.round(score.total)}</div>
  <div class="bar" aria-hidden="true">
    {#each parts as p}
      {#if p.v > 0}<span style="width:{p.v}%; background:{p.c}"></span>{/if}
    {/each}
  </div>
</div>

<style>
  .score {
    width: 52px;
    flex: none;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    cursor: help;
  }
  .num {
    font-size: 20px;
    font-weight: 700;
    line-height: 1.1;
    font-variant-numeric: tabular-nums;
  }
  .high .num {
    color: var(--ok);
  }
  .mid .num {
    color: var(--warn);
  }
  .low .num {
    color: var(--ink-3);
  }
  .bar {
    width: 44px;
    height: 5px;
    border-radius: 3px;
    background: #e9ecef;
    display: flex;
    overflow: hidden;
  }
  .bar span {
    display: block;
    height: 100%;
  }
</style>
