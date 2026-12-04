<script lang="ts">
  // 텍스트 안의 에러코드를 노란색으로 표시
  import { codeRegex, highlightCodes } from '../lib/format';

  let { text, codes = [] }: { text: string; codes?: string[] } = $props();
  const segs = $derived(highlightCodes(text, codeRegex(codes)));
</script>

{#each segs as s}{#if s.hit}<mark>{s.text}</mark>{:else}{s.text}{/if}{/each}
