import type { Status } from './types';

export const STATUS_LABEL: Record<Status, string> = {
  resolved: '해결',
  workaround: '임시 조치',
  open: '미해결',
};

/** "2026-12-04T13:30:00+09:00" → "2026-12-04" */
export function day(ts: string | null | undefined): string {
  return ts ? ts.slice(0, 10) : '';
}

/** "2026-12-04T13:30:00+09:00" → "2026-12-04 13:30" */
export function dateTime(ts: string | null | undefined): string {
  if (!ts) return '';
  return ts.slice(0, 16).replace('T', ' ');
}

/** 오늘이면 시각만 */
export function shortTime(ts: string | null | undefined): string {
  if (!ts) return '-';
  const today = new Date();
  const d = ts.slice(0, 10);
  const t = `${today.getFullYear()}-${String(today.getMonth() + 1).padStart(2, '0')}-${String(today.getDate()).padStart(2, '0')}`;
  return d === t ? ts.slice(11, 16) : dateTime(ts);
}

export function minutes(m: number | null | undefined): string {
  if (m === null || m === undefined) return '';
  if (m < 60) return `${m}분`;
  const h = Math.floor(m / 60);
  const r = m % 60;
  return r ? `${h}시간 ${r}분` : `${h}시간`;
}

export function splitList(s: string): string[] {
  return s
    .split(/[,;\n]/)
    .map((x) => x.trim())
    .filter(Boolean);
}

export function joinList(xs: string[] | undefined): string {
  return (xs ?? []).join(', ');
}

/** 코드 표기 통일 (Rust canonical_code 와 같게) */
export function canonicalCode(c: string): string {
  return c.replace(/[-_\s]/g, '').toUpperCase();
}

function escapeRe(s: string): string {
  return s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

/** 원문에서 코드 위치를 찾는 정규식: ALM102 → ALM[-_ ]?102 */
export function codeRegex(codes: string[]): RegExp | null {
  const parts = codes
    .filter(Boolean)
    .map((c) => {
      const m = /^([A-Z]+)(\d+)$/.exec(c);
      return m ? `${escapeRe(m[1])}[-_ ]?${m[2]}` : escapeRe(c);
    });
  if (!parts.length) return null;
  return new RegExp(`(?<![A-Za-z0-9])(?:${parts.join('|')})(?![A-Za-z0-9])`, 'gi');
}

export interface Segment {
  text: string;
  hit: boolean;
}

/** 텍스트를 코드 하이라이트 조각으로 ({@html} 안 쓰려고) */
export function highlightCodes(text: string, re: RegExp | null): Segment[] {
  if (!re || !text) return [{ text, hit: false }];
  const out: Segment[] = [];
  let last = 0;
  re.lastIndex = 0;
  for (const m of text.matchAll(re)) {
    const i = m.index ?? 0;
    if (i > last) out.push({ text: text.slice(last, i), hit: false });
    out.push({ text: m[0], hit: true });
    last = i + m[0].length;
  }
  if (last < text.length) out.push({ text: text.slice(last), hit: false });
  return out;
}

export function scoreClass(total: number): string {
  if (total >= 60) return 'high';
  if (total >= 30) return 'mid';
  return 'low';
}

export function scoreTitle(s: {
  code: number;
  equip: number;
  pattern: number;
  text: number;
  helpful: number;
  penalty: number;
  total: number;
}): string {
  return [
    `총점 ${s.total} / 100`,
    `에러코드 ${s.code} / 40`,
    `장비 ${s.equip} / 15`,
    `로그 패턴 ${s.pattern} / 25`,
    `전문검색 ${s.text} / 15`,
    `도움됨 ${s.helpful} / 5`,
    s.penalty ? `감점 -${s.penalty}` : '',
  ]
    .filter(Boolean)
    .join('\n');
}
