export type Locale = "en" | "ru";

export interface UiConfig {
  theme: string;
  show_help: boolean;
}

export interface SoundConfig {
  enabled: boolean;
  volume: number;
  on_success: boolean;
  on_error: boolean;
  success_file: string;
  error_file: string;
}

export interface ProgressConfig {
  enabled: boolean;
}

export interface GlobalConfig {
  locale: Locale;
  ui: UiConfig;
  sounds: SoundConfig;
  progress: ProgressConfig;
}

export interface AppStatus {
  app: string;
  version: string;
  platform: string;
  configDir: string;
  configPath: string;
  configExists: boolean;
  usesDefaults: boolean;
}

export interface RepoSnapshot {
  path: string;
  branch: string;
  head: string | null;
  clean: boolean;
}

export interface ChangeDto {
  path: string;
  kind: string;
  oldKind: string | null;
  newKind: string | null;
  oldSize: number | null;
  newSize: number | null;
}

export interface ConflictDto {
  path: string;
  reason: string;
}

export interface StatusDto {
  branch: string;
  head: string | null;
  clean: boolean;
  staged: ChangeDto[];
  unstaged: ChangeDto[];
  untracked: string[];
  conflicts: ConflictDto[];
  merging: boolean;
}

export interface CommitDto {
  id: string;
  short: string;
  parents: string[];
  author: string;
  message: string;
  timestamp: number;
}

export interface CommitDetailDto {
  commit: CommitDto;
  changes: ChangeDto[];
}

export interface BranchDto {
  name: string;
  commit: string;
  current: boolean;
}

export interface TagDto {
  name: string;
  commit: string;
  annotated: boolean;
  message: string | null;
}

export interface FileDto {
  path: string;
  kind: string;
  size: number;
  mode: number;
  absolute: string;
  exists: boolean;
}

export interface FileContentDto {
  path: string;
  kind: string;
  size: number;
  absolute: string;
  exists: boolean;
  text: string | null;
  binary: boolean;
  truncated: boolean;
}

export interface AddResultDto {
  files: number;
  dirs: number;
  symlinks: number;
  newChunks: number;
  storedBytes: number;
  removed: number;
}

export interface CommitResultDto {
  id: string;
  short: string;
  entries: number;
  message: string;
}

export interface MergeDto {
  outcome: string;
  source: string;
  commit: string;
  entries: number;
  conflicts: ConflictDto[];
  message: string;
}

export interface Notice {
  kind: "ok" | "error";
  text: string;
}

export type Tab = "changes" | "history" | "branches" | "files" | "settings";
