// 화면 전체 상태 (Svelte 5 runes). 화면을 오가도 검색 결과가 남아 있게 모듈에 둠.

import { api } from './api';
import type { AppStatus, CaseDraft, RecentValues, SearchResponse } from './types';

export type Route =
  | { name: 'search' }
  | { name: 'case'; id: string }
  | { name: 'edit'; id?: string; prefill?: Partial<CaseDraft> }
  | { name: 'settings' };

export const app = $state({
  route: { name: 'search' } as Route,
  status: null as AppStatus | null,
  recent: { models: [], units: [], processes: [] } as RecentValues,
  toast: null as { text: string; kind: 'ok' | 'err' } | null,
  /** 수정 화면에서 저장 안 한 내용이 있는지 (화면 이동 전 확인용) */
  dirty: false,
});

export const search = $state({
  text: '',
  model: '',
  unit: '',
  onlyModel: false,
  resp: null as SearchResponse | null,
  loading: false,
  error: '',
  selected: -1,
  /** 상세 화면에서 이번 세션에 도움됨 누른 케이스 */
  helped: [] as string[],
});

export function go(r: Route) {
  if (app.dirty && app.route.name === 'edit' && !confirm('저장하지 않은 내용이 있습니다. 나갈까요?')) return;
  app.dirty = false;
  app.route = r;
}

let toastTimer: ReturnType<typeof setTimeout> | undefined;
export function toast(text: string, kind: 'ok' | 'err' = 'ok') {
  app.toast = { text, kind };
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => (app.toast = null), kind === 'err' ? 6000 : 2500);
}

export async function refreshStatus() {
  try {
    app.status = await api.status();
  } catch {
    /* 상태 표시줄만 못 바꿈 */
  }
}

export async function refreshRecent() {
  try {
    app.recent = await api.recentValues();
  } catch {
    /* 설정 전이면 비어 있음 */
  }
}

/** 검색 화면 내용으로 새 케이스 초안 만들기 (사용 흐름 4번: 검색창 내용 그대로 등록) */
export async function draftFromSearch(): Promise<Partial<CaseDraft>> {
  const text = search.text.trim();
  const codes = search.resp?.codes ?? [];
  const lines = text.split('\n').filter((l) => l.trim()).length;
  const looksLikeLog = lines >= 2 || codes.length > 0 || text.length > 80;
  return {
    equip_model: search.model.trim(),
    equip_unit: search.unit.trim(),
    error_codes: codes,
    raw_log: looksLikeLog ? text : '',
    symptom: looksLikeLog ? '' : text,
  };
}
