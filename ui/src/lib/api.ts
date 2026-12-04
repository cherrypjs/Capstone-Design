// 백엔드 호출. Tauri 앱이면 invoke('api'), 브라우저 개발 모드면 tdfix-cli serve 의 /api/<명령>.
// 어느 쪽이든 Rust 의 App::dispatch 하나로 들어감.

import type {
  Analysis,
  ApiError,
  AppStatus,
  Case,
  CaseDetail,
  CaseDraft,
  ImportReport,
  RecentValues,
  SearchHit,
  SearchQuery,
  SearchResponse,
} from './types';

export const isTauri = typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;

function toApiError(e: unknown): ApiError {
  if (e && typeof e === 'object' && 'kind' in e && 'message' in e) return e as ApiError;
  if (typeof e === 'string') {
    try {
      const parsed = JSON.parse(e);
      if (parsed && parsed.kind) return parsed as ApiError;
    } catch {
      /* 문자열 그대로 */
    }
    return { kind: 'other', message: e };
  }
  return { kind: 'other', message: e instanceof Error ? e.message : String(e) };
}

export async function call<T>(cmd: string, args: object = {}): Promise<T> {
  if (isTauri) {
    const { invoke } = await import('@tauri-apps/api/core');
    try {
      return await invoke<T>('api', { cmd, args });
    } catch (e) {
      throw toApiError(e);
    }
  }
  let res: Response;
  try {
    res = await fetch(`/api/${cmd}`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(args),
    });
  } catch (e) {
    throw { kind: 'io', message: '개발 서버에 연결할 수 없습니다 (tdfix-cli serve)' } satisfies ApiError;
  }
  const data = await res.json().catch(() => null);
  if (!res.ok) throw toApiError(data ?? `HTTP ${res.status}`);
  return data as T;
}

export const api = {
  status: () => call<AppStatus>('status'),
  saveSettings: (share_root: string, user_name: string) => call<AppStatus>('save_settings', { share_root, user_name }),
  analyze: (text: string) => call<Analysis>('analyze', { text }),
  search: (q: SearchQuery) => call<SearchResponse>('search', q),
  getCase: (id: string, query_text?: string) => call<CaseDetail>('get_case', { id, query_text }),
  similar: (id: string, n = 3) => call<SearchHit[]>('similar', { id, n }),
  createCase: (draft: CaseDraft) => call<Case>('create_case', { draft }),
  updateCase: (id: string, base_rev: number, draft: CaseDraft) => call<Case>('update_case', { id, base_rev, draft }),
  deleteCase: (id: string, base_rev: number) => call<Case>('delete_case', { id, base_rev }),
  restoreCase: (id: string, base_rev: number) => call<Case>('restore_case', { id, base_rev }),
  markHelpful: (id: string, codes: string[]) => call<{ helpful: number }>('mark_helpful', { id, codes }),
  recentValues: () => call<RecentValues>('recent_values'),
  syncNow: (full = false) => call<AppStatus>('sync_now', { full }),
  rebuildIndex: () => call<AppStatus>('rebuild_index'),
  importCsv: (path: string, default_model: string, dry_run: boolean) =>
    call<ImportReport>('import_csv', { path, default_model, dry_run }),
};

/** 폴더 고르기 (Tauri 에서만. 브라우저면 null → 경로 직접 입력) */
export async function pickFolder(): Promise<string | null> {
  if (!isTauri) return null;
  const { open } = await import('@tauri-apps/plugin-dialog');
  const r = await open({ directory: true, multiple: false, title: '공유폴더 선택' });
  return typeof r === 'string' ? r : null;
}

export async function pickCsv(): Promise<string | null> {
  if (!isTauri) return null;
  const { open } = await import('@tauri-apps/plugin-dialog');
  const r = await open({
    multiple: false,
    title: '기존 조치이력 CSV 선택',
    filters: [{ name: 'CSV / 텍스트', extensions: ['csv', 'txt', 'tsv'] }],
  });
  return typeof r === 'string' ? r : null;
}
