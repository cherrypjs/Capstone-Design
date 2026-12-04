// Rust 쪽 구조체와 같은 모양 (crates/core, crates/store, crates/service)

export type Status = 'resolved' | 'workaround' | 'open';

export interface CaseDraft {
  equip_model: string;
  equip_unit: string;
  process: string;
  error_codes: string[];
  symptom: string;
  raw_log: string;
  cause: string;
  action: string;
  parts: string[];
  downtime_min: number | null;
  status: Status;
  tags: string[];
}

export interface Case extends CaseDraft {
  id: string;
  rev: number;
  created_at: string;
  updated_at: string;
  author: string;
  updated_by?: string;
  deleted: boolean;
  import_key?: string;
}

export interface ScoreBreakdown {
  code: number;
  equip: number;
  pattern: number;
  text: number;
  helpful: number;
  penalty: number;
  total: number;
}

export interface SearchHit {
  id: string;
  rev: number;
  score: ScoreBreakdown;
  equip_model: string;
  equip_unit: string;
  process: string;
  error_codes: string[];
  symptom: string;
  cause: string;
  action: string;
  downtime_min: number | null;
  status: Status;
  created_at: string;
  updated_at: string;
  author: string;
  helpful: number;
  matched_codes: string[];
  matched_lines: string[];
  matched_line_count: number;
  reasons: string[];
}

export interface SearchQuery {
  text: string;
  equip_model?: string;
  equip_unit?: string;
  only_model?: boolean;
  codes?: string[];
  limit?: number;
  exclude_id?: string;
}

export interface SearchResponse {
  mode: 'search' | 'recent';
  hits: SearchHit[];
  codes: string[];
  line_count: number;
  candidates: number;
  took_ms: number;
}

export interface CaseDetail {
  case: Case;
  helpful: number;
  from_cache: boolean;
  highlight_lines: number[];
}

export interface FieldError {
  field: string;
  message: string;
}

export interface ApiError {
  kind: 'validation' | 'conflict' | 'not_found' | 'not_configured' | 'io' | 'bad_request' | 'other' | string;
  message: string;
  errors?: FieldError[];
  current?: Case;
}

export interface SyncIssue {
  path: string;
  message: string;
}

export interface SyncReport {
  mode: string;
  dirs_scanned: number;
  dirs_skipped: number;
  files_seen: number;
  added: number;
  updated: number;
  removed: number;
  feedback_files: number;
  config_reloaded: boolean;
  issues: SyncIssue[];
  took_ms: number;
  finished_at: string;
}

export interface IndexStatus {
  cases: number;
  deleted: number;
  last_sync: string | null;
  last_full_sync: string | null;
  config_error: string | null;
  index_path: string;
  share_root: string;
}

export interface Settings {
  share_root: string;
  user_name: string;
}

export interface AppStatus {
  version: string;
  configured: boolean;
  settings: Settings;
  local_dir: string;
  open_error: string | null;
  offline: string | null;
  index: IndexStatus | null;
  sync: {
    running: boolean;
    last: SyncReport | null;
    last_error: string | null;
    generation: number;
  };
}

export interface RecentValues {
  models: string[];
  units: string[];
  processes: string[];
}

export interface Analysis {
  codes: string[];
  lines: string[];
}

export interface ImportedRow {
  row: number;
  draft: CaseDraft;
  created_at: string | null;
  author: string | null;
  import_key: string;
}

export interface ImportReport {
  encoding: string;
  delimiter: string;
  total_rows: number;
  imported: number;
  skipped_duplicate: number;
  failed: { row: number; message: string }[];
  mapping: [string, string][];
  unmapped: string[];
  preview: ImportedRow[];
  dry_run: boolean;
}

export function emptyDraft(): CaseDraft {
  return {
    equip_model: '',
    equip_unit: '',
    process: '',
    error_codes: [],
    symptom: '',
    raw_log: '',
    cause: '',
    action: '',
    parts: [],
    downtime_min: null,
    status: 'resolved',
    tags: [],
  };
}
