import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import type { ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import { openPath, revealItemInDir } from "@tauri-apps/plugin-opener";
import "./App.css";
import type {
  AddResultDto,
  AppStatus,
  BranchDto,
  ChangeDto,
  CommitDetailDto,
  CommitDto,
  CommitResultDto,
  FileContentDto,
  FileDto,
  GlobalConfig,
  MergeDto,
  Notice,
  RepoSnapshot,
  StatusDto,
  Tab,
  TagDto,
} from "./types";
import { fill, messages } from "./i18n";
import type { Messages } from "./i18n";
import { Settings } from "./Settings";
import {
  AlertIcon,
  BoltMark,
  BranchIcon,
  ChangesIcon,
  CloseIcon,
  CommitIcon,
  ExternalIcon,
  FilesIcon,
  FolderIcon,
  HistoryIcon,
  MergeIcon,
  PlusIcon,
  ReloadIcon,
  SettingsIcon,
  TagIcon,
  TrashIcon,
} from "./icons";

const defaultConfig: GlobalConfig = {
  locale: "en",
  ui: { theme: "volt-dark", show_help: true },
  sounds: {
    enabled: false,
    volume: 60,
    on_success: true,
    on_error: true,
    success_file: "",
    error_file: "",
  },
  progress: { enabled: true },
};

interface ViewerState {
  commit: string | null;
  path: string;
  content: FileContentDto | null;
  error: string | null;
  loading: boolean;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KiB", "MiB", "GiB", "TiB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value >= 10 ? Math.round(value) : value.toFixed(1)} ${units[unit]}`;
}

function formatDate(seconds: number, locale: string): string {
  const date = new Date(seconds * 1000);
  if (Number.isNaN(date.getTime())) return String(seconds);
  return new Intl.DateTimeFormat(locale === "ru" ? "ru-RU" : "en-US", {
    dateStyle: "medium",
    timeStyle: "short",
  }).format(date);
}

function baseName(path: string): string {
  const parts = path.split(/[\\/]/).filter(Boolean);
  return parts.length ? parts[parts.length - 1] : path;
}

function kindLabel(t: Messages, kind: string): string {
  if (kind === "added") return t.kindAdded;
  if (kind === "deleted") return t.kindDeleted;
  if (kind === "metadata") return t.kindMetadata;
  if (kind === "type") return t.kindType;
  return t.kindContent;
}

function outcomeLabel(t: Messages, outcome: string): string {
  if (outcome === "fast-forward") return t.outcomeFastForward;
  if (outcome === "up-to-date") return t.outcomeUpToDate;
  if (outcome === "conflicts") return t.outcomeConflicts;
  if (outcome === "aborted") return t.outcomeAborted;
  return t.outcomeClean;
}

function NavItem({
  active,
  icon,
  label,
  count,
  onClick,
}: {
  active: boolean;
  icon: ReactNode;
  label: string;
  count?: number;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      className={`nav-item${active ? " is-active" : ""}`}
      aria-current={active ? "page" : undefined}
      onClick={onClick}
    >
      <span className="nav-icon" aria-hidden="true">
        {icon}
      </span>
      <span className="nav-label">{label}</span>
      {count ? <span className="nav-count">{count}</span> : null}
    </button>
  );
}

function ChangeGroup({
  title,
  changes,
  paths,
  empty,
  t,
}: {
  title: string;
  changes?: ChangeDto[];
  paths?: string[];
  empty: string;
  t: Messages;
}) {
  const count = changes?.length ?? paths?.length ?? 0;
  return (
    <section className="group">
      <header className="group-head">
        <h2>{title}</h2>
        <span className="count mono">{count}</span>
      </header>
      {count === 0 ? (
        <p className="group-empty">{empty}</p>
      ) : (
        <ul className="rows">
          {changes
            ? changes.map((change) => (
                <li key={change.path} className="row">
                  <span className={`kind kind-${change.kind}`}>{kindLabel(t, change.kind)}</span>
                  <span className="row-path mono" title={change.path}>
                    {change.path}
                  </span>
                </li>
              ))
            : paths?.map((path) => (
                <li key={path} className="row">
                  <span className="kind kind-new">{t.kindUntracked}</span>
                  <span className="row-path mono" title={path}>
                    {path}
                  </span>
                </li>
              ))}
        </ul>
      )}
    </section>
  );
}

function Viewer({
  state,
  t,
  onClose,
  onError,
}: {
  state: ViewerState;
  t: Messages;
  onClose: () => void;
  onError: (text: string) => void;
}) {
  const closeRef = useRef<HTMLButtonElement>(null);
  const content = state.content;

  useEffect(() => {
    closeRef.current?.focus();
  }, [state.path]);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const act = async (action: () => Promise<void>) => {
    try {
      await action();
    } catch (error) {
      onError(String(error));
    }
  };

  const isSymlink = content?.kind === "symlink";
  const isGitlink = content?.kind === "gitlink";

  return (
    <div
      className="overlay"
      onMouseDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <section
        className="viewer"
        role="dialog"
        aria-modal="true"
        aria-labelledby="viewer-title"
      >
        <header className="viewer-head">
          <div className="viewer-title">
            <h2 id="viewer-title" className="mono" title={state.path}>
              {state.path}
            </h2>
            <div className="badges">
              {content && !content.exists ? (
                <span className="badge badge-warn">{t.deletedFromDisk}</span>
              ) : null}
              {state.commit ? <span className="badge">{t.fromRepository}</span> : null}
              {content?.binary ? <span className="badge">{t.binaryFile}</span> : null}
              {content?.truncated ? <span className="badge">{t.truncatedText}</span> : null}
              {isSymlink ? <span className="badge">{t.symlinkTarget}</span> : null}
              {isGitlink ? <span className="badge">{t.gitlinkTarget}</span> : null}
            </div>
          </div>
          <div className="viewer-actions">
            {content?.exists ? (
              <>
                <button
                  type="button"
                  className="button ghost"
                  onClick={() => void act(() => openPath(content.absolute))}
                >
                  <ExternalIcon />
                  {t.openFile}
                </button>
                <button
                  type="button"
                  className="button ghost"
                  onClick={() => void act(() => revealItemInDir(content.absolute))}
                >
                  <FolderIcon />
                  {t.revealFile}
                </button>
              </>
            ) : null}
            <button
              ref={closeRef}
              type="button"
              className="icon-button"
              aria-label={t.close}
              title={t.close}
              onClick={onClose}
            >
              <CloseIcon />
            </button>
          </div>
        </header>

        <div className="viewer-body">
          {state.loading ? (
            <p className="muted">{t.viewerLoading}</p>
          ) : state.error ? (
            <p className="viewer-error">{state.error}</p>
          ) : content ? (
            content.binary ? (
              <p className="muted">
                {t.binaryFile}, {formatBytes(content.size)}
              </p>
            ) : isGitlink || isSymlink ? (
              <pre className="viewer-text mono">{content.text}</pre>
            ) : content.text !== null ? (
              <pre className="viewer-text mono">{content.text}</pre>
            ) : (
              <p className="muted">{t.binaryFile}, {formatBytes(content.size)}</p>
            )
          ) : null}
        </div>

        {content ? (
          <footer className="viewer-foot">
            <span className="muted small mono" title={content.absolute}>
              {content.absolute}
            </span>
            <span className="muted small">{formatBytes(content.size)}</span>
          </footer>
        ) : null}
      </section>
    </div>
  );
}

function App() {
  const [appStatus, setAppStatus] = useState<AppStatus | null>(null);
  const [config, setConfig] = useState<GlobalConfig>(defaultConfig);
  const [saved, setSaved] = useState<GlobalConfig>(defaultConfig);
  const [notice, setNotice] = useState<Notice | null>(null);
  const [repo, setRepo] = useState<RepoSnapshot | null>(null);
  const [tab, setTab] = useState<Tab>("changes");
  const [busy, setBusy] = useState(false);

  const [status, setStatus] = useState<StatusDto | null>(null);
  const [log, setLog] = useState<CommitDto[]>([]);
  const [branches, setBranches] = useState<BranchDto[]>([]);
  const [tags, setTags] = useState<TagDto[]>([]);

  const [selected, setSelected] = useState<string | null>(null);
  const [detail, setDetail] = useState<CommitDetailDto | null>(null);
  const [detailLoading, setDetailLoading] = useState(false);

  const [message, setMessage] = useState("");
  const [branchName, setBranchName] = useState("");
  const [tagName, setTagName] = useState("");
  const [tagMessage, setTagMessage] = useState("");
  const [mergeSource, setMergeSource] = useState("");

  const [fileScope, setFileScope] = useState<"head" | "worktree">("head");
  const [filter, setFilter] = useState("");
  const [files, setFiles] = useState<FileDto[]>([]);
  const [filesLoading, setFilesLoading] = useState(false);

  const [viewer, setViewer] = useState<ViewerState | null>(null);

  const locale = config.locale;
  const t = messages[locale];

  useEffect(() => {
    document.documentElement.dataset.theme = config.ui.theme === "volt-light" ? "light" : "dark";
    document.documentElement.lang = locale;
    document.title = repo ? `${baseName(repo.path)} · Volt Desktop` : "Volt Desktop";
  }, [config.ui.theme, locale, repo]);

  const refreshAll = useCallback(async () => {
    try {
      const [snapshot, nextStatus, nextLog, nextBranches, nextTags] = await Promise.all([
        invoke<RepoSnapshot | null>("current_repo"),
        invoke<StatusDto>("repo_status"),
        invoke<CommitDto[]>("commit_log"),
        invoke<BranchDto[]>("list_branches"),
        invoke<TagDto[]>("list_tags"),
      ]);
      setRepo(snapshot);
      setStatus(nextStatus);
      setLog(nextLog);
      setBranches(nextBranches);
      setTags(nextTags);
      setSelected((current) =>
        current && nextLog.some((row) => row.id === current) ? current : nextLog[0]?.id ?? null,
      );
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    }
  }, []);

  const loadConfig = useCallback(async () => {
    const next = await invoke<GlobalConfig>("load_config");
    setConfig(next);
    setSaved(next);
    setAppStatus(await invoke<AppStatus>("app_status"));
    return next;
  }, []);

  useEffect(() => {
    let cancelled = false;
    (async () => {
      try {
        const [nextStatus, nextConfig, snapshot] = await Promise.all([
          invoke<AppStatus>("app_status"),
          invoke<GlobalConfig>("load_config"),
          invoke<RepoSnapshot | null>("current_repo"),
        ]);
        if (cancelled) return;
        setAppStatus(nextStatus);
        setConfig(nextConfig);
        setSaved(nextConfig);
        setRepo(snapshot);
        if (snapshot) await refreshAll();
      } catch (error) {
        if (!cancelled) setNotice({ kind: "error", text: String(error) });
      }
    })();
    return () => {
      cancelled = true;
    };
  }, [refreshAll]);

  useEffect(() => {
    if (tab !== "history") return;
    setSelected((current) =>
      current && log.some((row) => row.id === current) ? current : log[0]?.id ?? null,
    );
  }, [tab, log]);

  useEffect(() => {
    if (!selected) {
      setDetail(null);
      return;
    }
    let cancelled = false;
    setDetailLoading(true);
    invoke<CommitDetailDto>("commit_detail", { hash: selected })
      .then((next) => {
        if (!cancelled) setDetail(next);
      })
      .catch((error) => {
        if (!cancelled) setNotice({ kind: "error", text: String(error) });
      })
      .finally(() => {
        if (!cancelled) setDetailLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [selected]);

  useEffect(() => {
    if (!repo || tab !== "files") return;
    if (fileScope === "head" && !status?.head) {
      setFiles([]);
      setFilesLoading(false);
      return;
    }
    let cancelled = false;
    setFilesLoading(true);
    const commit = fileScope === "head" ? status?.head ?? null : null;
    invoke<FileDto[]>("list_files", { commit })
      .then((rows) => {
        if (!cancelled) setFiles(rows);
      })
      .catch((error) => {
        if (!cancelled) setNotice({ kind: "error", text: String(error) });
      })
      .finally(() => {
        if (!cancelled) setFilesLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [repo, tab, fileScope, status?.head]);

  const run = useCallback(
    async (action: () => Promise<string | null>) => {
      setBusy(true);
      try {
        const text = await action();
        await refreshAll();
        if (text) setNotice({ kind: "ok", text });
      } catch (error) {
        setNotice({ kind: "error", text: `${t.opFailed}: ${String(error)}` });
      } finally {
        setBusy(false);
      }
    },
    [refreshAll, t.opFailed],
  );

  const openRepository = useCallback(async () => {
    try {
      const picked = await openDialog({ directory: true, multiple: false, title: t.openRepoTitle });
      if (typeof picked !== "string") return;
      setBusy(true);
      const snapshot = await invoke<RepoSnapshot>("open_repo", { path: picked });
      setRepo(snapshot);
      setTab("changes");
      setSelected(null);
      setNotice(null);
      await refreshAll();
    } catch (error) {
      setNotice({ kind: "error", text: `${t.openFailed}: ${String(error)}` });
    } finally {
      setBusy(false);
    }
  }, [refreshAll, t.openFailed, t.openRepoTitle]);

  const initRepository = useCallback(async () => {
    try {
      const picked = await openDialog({ directory: true, multiple: false, title: t.newRepoTitle });
      if (typeof picked !== "string") return;
      setBusy(true);
      const snapshot = await invoke<RepoSnapshot>("init_repo", { path: picked });
      setRepo(snapshot);
      setTab("changes");
      setSelected(null);
      setNotice(null);
      await refreshAll();
    } catch (error) {
      setNotice({ kind: "error", text: `${t.initFailed}: ${String(error)}` });
    } finally {
      setBusy(false);
    }
  }, [refreshAll, t.initFailed, t.newRepoTitle]);

  const closeRepository = useCallback(async () => {
    try {
      await invoke("close_repo");
      setRepo(null);
      setStatus(null);
      setLog([]);
      setBranches([]);
      setTags([]);
      setFiles([]);
      setSelected(null);
      setDetail(null);
      setViewer(null);
      setMergeSource("");
      setTab("changes");
      setNotice(null);
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    }
  }, []);

  const stageAll = useCallback(
    () =>
      run(async () => {
        const result = await invoke<AddResultDto>("stage_all");
        return fill(t.stagedResult, {
          files: result.files,
          size: formatBytes(result.storedBytes),
          removed: result.removed,
        });
      }),
    [run, t.stagedResult],
  );

  const commitChanges = useCallback(
    () =>
      run(async () => {
        const result = await invoke<CommitResultDto>("commit_changes", {
          message: message.trim(),
        });
        setMessage("");
        return fill(t.committedResult, { short: result.short, n: result.entries });
      }),
    [message, run, t.committedResult],
  );

  const createBranch = useCallback(() => {
    const name = branchName.trim();
    if (!name) return;
    void run(async () => {
      await invoke<string>("create_branch", { name });
      setBranchName("");
      const rows = await invoke<BranchDto[]>("list_branches");
      const created = rows.find((row) => row.name === name);
      return fill(t.branchCreated, { name, short: created?.commit.slice(0, 8) ?? "" });
    });
  }, [branchName, run, t.branchCreated]);

  const checkoutBranch = useCallback(
    (name: string) =>
      run(async () => {
        await invoke<string>("checkout_branch", { name });
        return fill(t.switchedBranch, { name });
      }),
    [run, t.switchedBranch],
  );

  const deleteBranch = useCallback(
    (name: string) => {
      if (!window.confirm(fill(t.confirmDeleteBranch, { name }))) return;
      void run(async () => {
        await invoke("delete_branch", { name });
        return fill(t.branchDeleted, { name });
      });
    },
    [run, t.branchDeleted, t.confirmDeleteBranch],
  );

  const createTag = useCallback(
    () =>
      run(async () => {
        const name = tagName.trim();
        if (!name) return null;
        const trimmed = tagMessage.trim();
        await invoke<TagDto>("create_tag", { name, message: trimmed ? trimmed : null });
        setTagName("");
        setTagMessage("");
        return fill(t.tagCreated, { name });
      }),
    [run, tagMessage, tagName, t.tagCreated],
  );

  const deleteTag = useCallback(
    (name: string) => {
      if (!window.confirm(fill(t.confirmDeleteTag, { name }))) return;
      void run(async () => {
        await invoke("delete_tag", { name });
        return fill(t.tagDeleted, { name });
      });
    },
    [run, t.confirmDeleteTag, t.tagDeleted],
  );

  const mergeBranch = useCallback(
    () =>
      run(async () => {
        const source = mergeSource.trim();
        if (!source) return null;
        const result = await invoke<MergeDto>("merge_branch", { source });
        setMergeSource("");
        if (result.conflicts.length > 0) setTab("changes");
        return fill(t.mergeResult, {
          outcome: outcomeLabel(t, result.outcome),
          source: result.source,
          n: result.entries,
        });
      }),
    [mergeSource, run, t],
  );

  const resolveConflicts = useCallback(
    (side: "ours" | "theirs") =>
      run(async () => {
        const result = await invoke<{ resolved: number; removed: number }>("resolve_conflicts", {
          side,
        });
        return fill(t.resolvedResult, { n: result.resolved });
      }),
    [run, t.resolvedResult],
  );

  const continueMerge = useCallback(
    () =>
      run(async () => {
        const result = await invoke<MergeDto>("merge_continue", { message: null });
        return fill(t.mergeResult, {
          outcome: outcomeLabel(t, result.outcome),
          source: result.source,
          n: result.entries,
        });
      }),
    [run, t],
  );

  const abortMerge = useCallback(() => {
    if (!window.confirm(t.confirmAbortMerge)) return;
    void run(async () => {
      await invoke<string>("merge_abort");
      return t.abortedResult;
    });
  }, [run, t.abortedResult, t.confirmAbortMerge]);

  const openViewer = useCallback(async (commit: string | null, path: string) => {
    setViewer({ commit, path, content: null, error: null, loading: true });
    try {
      const content = await invoke<FileContentDto>("read_file", { commit, path });
      setViewer((current) =>
        current && current.path === path && current.commit === commit
          ? { ...current, content, loading: false }
          : current,
      );
    } catch (error) {
      setViewer((current) =>
        current && current.path === path && current.commit === commit
          ? { ...current, error: String(error), loading: false }
          : current,
      );
    }
  }, []);

  const closeViewer = useCallback(() => setViewer(null), []);

  const saveConfig = useCallback(async () => {
    try {
      await invoke<string>("save_config", { config });
      setSaved(config);
      setAppStatus(await invoke<AppStatus>("app_status"));
      setNotice({ kind: "ok", text: messages[config.locale].saved });
    } catch (error) {
      setNotice({
        kind: "error",
        text: `${messages[config.locale].saveFailed}: ${String(error)}`,
      });
    }
  }, [config]);

  const reloadConfig = useCallback(async () => {
    try {
      const next = await loadConfig();
      setNotice({ kind: "ok", text: messages[next.locale].reloaded });
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    }
  }, [loadConfig]);

  const filteredFiles = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    if (!needle) return files;
    return files.filter((file) => file.path.toLowerCase().includes(needle));
  }, [files, filter]);

  const fileCommit = fileScope === "head" ? status?.head ?? null : null;
  const changeCount = status
    ? status.staged.length + status.unstaged.length + status.untracked.length + status.conflicts.length
    : 0;

  const renderRepository = () => {
    if (!status) {
      return (
        <div className="tab-body">
          <p className="muted" role="status">
            {t.working}
          </p>
        </div>
      );
    }

    if (tab === "changes") {
      return (
        <div className="tab-body">
          <div className="panel-head">
            <div>
              <h1>{t.changesTitle}</h1>
              <p>{t.changesHint}</p>
            </div>
            <div className="head-actions">
              <span className="chip mono" title={t.branch}>
                {status.branch}
              </span>
              <button
                type="button"
                className="button"
                onClick={() => void stageAll()}
                disabled={busy}
              >
                <PlusIcon />
                {t.stageAll}
              </button>
            </div>
          </div>

          {status.merging ? (
            <section className="banner is-warn" aria-labelledby="conflict-title">
              <div className="banner-head">
                <AlertIcon />
                <div>
                  <h2 id="conflict-title">
                    {status.conflicts.length > 0 ? t.conflictTitle : t.mergeReadyTitle}
                  </h2>
                  <p>{status.conflicts.length > 0 ? t.conflictHint : t.mergeReadyHint}</p>
                </div>
              </div>
              {status.conflicts.length > 0 ? (
                <ul className="conflict-list">
                  {status.conflicts.map((conflict) => (
                    <li key={conflict.path}>
                      <span className="mono">{conflict.path}</span>
                      <span className="muted small">{conflict.reason}</span>
                    </li>
                  ))}
                </ul>
              ) : null}
              <div className="banner-actions">
                {status.conflicts.length > 0 ? (
                  <>
                    <button
                      type="button"
                      className="button"
                      onClick={() => void resolveConflicts("ours")}
                      disabled={busy}
                    >
                      {t.takeOurs}
                    </button>
                    <button
                      type="button"
                      className="button"
                      onClick={() => void resolveConflicts("theirs")}
                      disabled={busy}
                    >
                      {t.takeTheirs}
                    </button>
                  </>
                ) : null}
                <button
                  type="button"
                  className="button primary"
                  onClick={() => void continueMerge()}
                  disabled={busy || status.conflicts.length > 0}
                >
                  {t.continueMerge}
                </button>
                <button
                  type="button"
                  className="button ghost"
                  onClick={() => void abortMerge()}
                  disabled={busy}
                >
                  {t.abortMerge}
                </button>
              </div>
            </section>
          ) : null}

          <section className="card commit-box">
            <label className="field-label" htmlFor="commit-message">
              {t.commitMessage}
            </label>
            <textarea
              id="commit-message"
              className="text-input textarea"
              rows={3}
              placeholder={t.commitPlaceholder}
              value={message}
              onChange={(event) => setMessage(event.target.value)}
              disabled={busy}
            />
            <div className="commit-actions">
              <span className="muted small">
                {status.staged.length > 0 ? t.commitHint : t.stagedFirst}
              </span>
              <button
                type="button"
                className="button primary"
                onClick={() => void commitChanges()}
                disabled={
                  busy || status.merging || message.trim().length === 0 || status.staged.length === 0
                }
              >
                <CommitIcon />
                {t.commit}
              </button>
            </div>
          </section>

          {status.clean ? (
            <div className="empty">
              <h2>{t.cleanTree}</h2>
              <p>{t.cleanTreeHint}</p>
            </div>
          ) : (
            <div className="change-groups">
              <ChangeGroup title={t.staged} changes={status.staged} empty={t.noStaged} t={t} />
              <ChangeGroup title={t.unstaged} changes={status.unstaged} empty={t.noUnstaged} t={t} />
              <ChangeGroup title={t.untracked} paths={status.untracked} empty={t.noUntracked} t={t} />
            </div>
          )}
        </div>
      );
    }

    if (tab === "history") {
      return (
        <div className="tab-body">
          <div className="panel-head">
            <div>
              <h1>{t.historyTitle}</h1>
              <p>{t.historyHint}</p>
            </div>
          </div>

          {log.length === 0 ? (
            <div className="empty">
              <h2>{t.noCommitsYet}</h2>
              <p>{t.noCommitsHint}</p>
            </div>
          ) : (
            <div className="history-split">
              <ol className="commit-list">
                {log.map((row) => (
                  <li key={row.id}>
                    <button
                      type="button"
                      className={`commit-item${selected === row.id ? " is-active" : ""}`}
                      aria-current={selected === row.id ? "true" : undefined}
                      onClick={() => setSelected(row.id)}
                    >
                      <span className="commit-short mono">{row.short}</span>
                      <span className="commit-message">{row.message}</span>
                      <span className="commit-meta">
                        {formatDate(row.timestamp, locale)} · {row.author}
                      </span>
                    </button>
                  </li>
                ))}
              </ol>

              <section className="card commit-detail">
                {detailLoading ? (
                  <p className="muted">{t.working}</p>
                ) : detail ? (
                  <>
                    <div className="commit-detail-head">
                      <div>
                        <h2 className="commit-title">{detail.commit.message}</h2>
                        <div className="badges">
                          <button
                            type="button"
                            className="badge mono"
                            title={t.copy}
                            onClick={() => void navigator.clipboard.writeText(detail.commit.id)}
                          >
                            {detail.commit.id}
                          </button>
                          <span className="badge">
                            {formatDate(detail.commit.timestamp, locale)}
                          </span>
                          <span className="badge">{detail.commit.author}</span>
                        </div>
                      </div>
                    </div>

                    {detail.commit.parents.length > 0 ? (
                      <div className="parents">
                        <span className="runtime-label">{t.parents}</span>
                        {detail.commit.parents.map((parent) => (
                          <span key={parent} className="badge mono">
                            {parent.slice(0, 8)}
                          </span>
                        ))}
                      </div>
                    ) : null}

                    <h3 className="detail-subhead">
                      {t.filesInCommit}
                      <span className="count mono">{detail.changes.length}</span>
                    </h3>

                    {detail.changes.length === 0 ? (
                      <p className="group-empty">{t.noFileChanges}</p>
                    ) : (
                      <ul className="rows">
                        {detail.changes.map((change) => (
                          <li key={change.path}>
                            <button
                              type="button"
                              className="row row-button"
                              onClick={() => void openViewer(detail.commit.id, change.path)}
                            >
                              <span className={`kind kind-${change.kind}`}>
                                {kindLabel(t, change.kind)}
                              </span>
                              <span className="row-path mono" title={change.path}>
                                {change.path}
                              </span>
                            </button>
                          </li>
                        ))}
                      </ul>
                    )}
                  </>
                ) : (
                  <div className="empty is-compact">
                    <h2>{t.selectCommit}</h2>
                    <p>{t.selectCommitHint}</p>
                  </div>
                )}
              </section>
            </div>
          )}
        </div>
      );
    }

    if (tab === "branches") {
      const others = branches.filter((row) => !row.current);
      return (
        <div className="tab-body">
          <div className="panel-head">
            <div>
              <h1>{t.branchesTitle}</h1>
              <p>{t.branchesHint}</p>
            </div>
          </div>

          <div className="cols">
            <section className="column">
              <div className="section-head">
                <h2>{t.branchesTitle}</h2>
                <p>{fill(t.mergeInto, { branch: status.branch })}</p>
              </div>

              <div className="card list-card">
                {branches.map((row) => (
                  <div key={row.name} className="row">
                    <BranchIcon />
                    <span className="row-path">{row.name}</span>
                    {row.current ? <span className="state-chip custom">{t.current}</span> : null}
                    <span className="muted mono small">{row.commit.slice(0, 8)}</span>
                    {!row.current ? (
                      <span className="row-actions">
                        <button
                          type="button"
                          className="button ghost"
                          onClick={() => void checkoutBranch(row.name)}
                          disabled={busy}
                        >
                          {t.checkout}
                        </button>
                        <button
                          type="button"
                          className="icon-button"
                          aria-label={`${t.delete} ${row.name}`}
                          title={`${t.delete} ${row.name}`}
                          onClick={() => void deleteBranch(row.name)}
                          disabled={busy}
                        >
                          <TrashIcon />
                        </button>
                      </span>
                    ) : null}
                  </div>
                ))}
              </div>

              <form
                className="card form-row"
                onSubmit={(event) => {
                  event.preventDefault();
                  createBranch();
                }}
              >
                <label className="field-label" htmlFor="branch-name">
                  {t.createBranch}
                </label>
                <div className="form-line">
                  <input
                    id="branch-name"
                    className="text-input mono"
                    value={branchName}
                    placeholder={t.branchNamePlaceholder}
                    onChange={(event) => setBranchName(event.target.value)}
                  />
                  <button
                    type="submit"
                    className="button"
                    disabled={busy || branchName.trim().length === 0}
                  >
                    <PlusIcon />
                    {t.create}
                  </button>
                </div>
              </form>
            </section>

            <section className="column">
              <div className="section-head">
                <h2>{t.mergeTitle}</h2>
                <p>{t.mergeHint}</p>
              </div>

              <form
                className="card form-row"
                onSubmit={(event) => {
                  event.preventDefault();
                  void mergeBranch();
                }}
              >
                <label className="field-label" htmlFor="merge-source">
                  {fill(t.mergeInto, { branch: status.branch })}
                </label>
                <div className="form-line">
                  <select
                    id="merge-source"
                    className="text-input"
                    value={mergeSource}
                    onChange={(event) => setMergeSource(event.target.value)}
                  >
                    <option value="">{t.mergeTitle}</option>
                    {others.map((row) => (
                      <option key={row.name} value={row.name}>
                        {row.name}
                      </option>
                    ))}
                  </select>
                  <button
                    type="submit"
                    className="button"
                    disabled={busy || mergeSource.length === 0}
                  >
                    <MergeIcon />
                    {t.merge}
                  </button>
                </div>
              </form>

              <div className="section-head">
                <h2>{t.tagsTitle}</h2>
                <p>{t.tagsHint}</p>
              </div>

              <div className="card list-card">
                {tags.length === 0 ? (
                  <p className="group-empty">{t.noTags}</p>
                ) : (
                  tags.map((tag) => (
                    <div key={tag.name} className="row">
                      <TagIcon />
                      <span className="row-path">{tag.name}</span>
                      <span className="badge">
                        {tag.annotated ? t.annotated : t.lightweight}
                      </span>
                      <span className="muted mono small">{tag.commit.slice(0, 8)}</span>
                      <span className="row-actions">
                        <button
                          type="button"
                          className="icon-button"
                          aria-label={`${t.delete} ${tag.name}`}
                          title={`${t.delete} ${tag.name}`}
                          onClick={() => void deleteTag(tag.name)}
                          disabled={busy}
                        >
                          <TrashIcon />
                        </button>
                      </span>
                    </div>
                  ))
                )}
              </div>

              <form
                className="card form-row"
                onSubmit={(event) => {
                  event.preventDefault();
                  void createTag();
                }}
              >
                <label className="field-label" htmlFor="tag-name">
                  {t.createTag}
                </label>
                <div className="form-line">
                  <input
                    id="tag-name"
                    className="text-input mono"
                    value={tagName}
                    placeholder={t.tagNamePlaceholder}
                    onChange={(event) => setTagName(event.target.value)}
                  />
                  <button
                    type="submit"
                    className="button"
                    disabled={busy || tagName.trim().length === 0}
                  >
                    <TagIcon />
                    {t.create}
                  </button>
                </div>
                <input
                  className="text-input"
                  value={tagMessage}
                  placeholder={t.tagMessagePlaceholder}
                  onChange={(event) => setTagMessage(event.target.value)}
                  aria-label={t.tagMessagePlaceholder}
                />
              </form>
            </section>
          </div>
        </div>
      );
    }

    return (
      <div className="tab-body">
        <div className="panel-head">
          <div>
            <h1>{t.filesTitle}</h1>
            <p>{t.filesHint}</p>
          </div>
        </div>

        <div className="files-bar">
          <div className="segmented" role="group" aria-label={t.filesTitle}>
            <button
              type="button"
              className={`segment${fileScope === "head" ? " is-active" : ""}`}
              aria-pressed={fileScope === "head"}
              onClick={() => setFileScope("head")}
            >
              {t.scopeRepo}
            </button>
            <button
              type="button"
              className={`segment${fileScope === "worktree" ? " is-active" : ""}`}
              aria-pressed={fileScope === "worktree"}
              onClick={() => setFileScope("worktree")}
            >
              {t.scopeWorktree}
            </button>
          </div>
          <input
            className="text-input mono"
            value={filter}
            placeholder={t.filterPlaceholder}
            aria-label={t.filterPlaceholder}
            onChange={(event) => setFilter(event.target.value)}
          />
          <span className="muted small mono">
            {fill(t.repoFileCount, { n: filteredFiles.length })}
          </span>
        </div>

        {filesLoading ? (
          <p className="muted" role="status">
            {t.working}
          </p>
        ) : filteredFiles.length === 0 ? (
          <div className="empty">
            <h2>{filter.trim() ? t.noMatches : t.noFiles}</h2>
            {!filter.trim() ? <p>{t.noFilesHint}</p> : null}
          </div>
        ) : (
          <ul className="rows file-rows">
            {filteredFiles.map((file) => (
              <li key={file.path}>
                <button
                  type="button"
                  className="file-row"
                  onClick={() => void openViewer(fileCommit, file.path)}
                >
                  <FilesIcon />
                  <span className="row-path mono" title={file.path}>
                    {file.path}
                  </span>
                  {!file.exists ? <span className="badge badge-warn">{t.deletedFromDisk}</span> : null}
                  <span className="muted mono small">{formatBytes(file.size)}</span>
                </button>
              </li>
            ))}
          </ul>
        )}
      </div>
    );
  };

  return (
    <div className="app">
      <header className="titlebar">
        <div className="brand">
          <span className="brand-mark">
            <BoltMark />
          </span>
          <div className="brand-text">
            <span className="brand-name">Volt</span>
            <span className="brand-suffix">Desktop</span>
          </div>
        </div>
        <div className="titlebar-meta">
          {repo ? (
            <>
              <span className="chip chip-repo mono" title={repo.path}>
                {baseName(repo.path)}
              </span>
              {status ? (
                <>
                  <span className="chip mono" title={t.branch}>
                    {status.branch}
                  </span>
                  <span
                    className={`status-dot ${status.clean ? "is-clean" : "is-dirty"}`}
                    aria-hidden="true"
                  />
                  <span className="status-text">{status.clean ? t.clean : t.dirty}</span>
                </>
              ) : null}
              <button
                type="button"
                className="icon-button"
                aria-label={t.refresh}
                title={t.refresh}
                onClick={() => void refreshAll()}
                disabled={busy}
              >
                <ReloadIcon />
              </button>
            </>
          ) : (
            <span className="status-text">{t.noRepo}</span>
          )}
          <span className="chip mono">{appStatus ? `v${appStatus.version}` : "…"}</span>
        </div>
      </header>

      <div className="workspace">
        <nav className="sidebar">
          {repo ? (
            <div className="nav-group">
              <span className="nav-group-label">{t.navRepository}</span>
              <NavItem
                active={tab === "changes"}
                icon={<ChangesIcon />}
                label={t.navChanges}
                count={changeCount}
                onClick={() => setTab("changes")}
              />
              <NavItem
                active={tab === "history"}
                icon={<HistoryIcon />}
                label={t.navHistory}
                onClick={() => setTab("history")}
              />
              <NavItem
                active={tab === "branches"}
                icon={<BranchIcon />}
                label={t.navBranches}
                onClick={() => setTab("branches")}
              />
              <NavItem
                active={tab === "files"}
                icon={<FilesIcon />}
                label={t.navFiles}
                onClick={() => setTab("files")}
              />
            </div>
          ) : null}

          <div className="nav-group">
            <span className="nav-group-label">{t.navApp}</span>
            <NavItem
              active={tab === "settings"}
              icon={<SettingsIcon />}
              label={t.navSettings}
              onClick={() => setTab("settings")}
            />
          </div>

          <div className="sidebar-foot">
            {repo ? (
              <>
                <span className="repo-path mono" title={repo.path}>
                  {repo.path}
                </span>
                <div className="sidebar-actions">
                  <button type="button" className="button ghost" onClick={() => void openRepository()}>
                    <FolderIcon />
                    {t.openAnother}
                  </button>
                  <button
                    type="button"
                    className="icon-button"
                    aria-label={t.closeRepo}
                    title={t.closeRepo}
                    onClick={() => void closeRepository()}
                  >
                    <CloseIcon />
                  </button>
                </div>
              </>
            ) : (
              <div className="sidebar-actions">
                <button type="button" className="button primary" onClick={() => void openRepository()}>
                  <FolderIcon />
                  {t.openRepo}
                </button>
              </div>
            )}
          </div>
        </nav>

        <main className="main">
          {tab === "settings" ? (
            <Settings
              config={config}
              saved={saved}
              status={appStatus}
              t={t}
              onConfig={setConfig}
              onSave={saveConfig}
              onReload={reloadConfig}
              setNotice={setNotice}
            />
          ) : repo ? (
            renderRepository()
          ) : (
            <div className="welcome">
              <div className="welcome-card">
                <span className="welcome-mark">
                  <BoltMark />
                </span>
                <h1>{t.noRepo}</h1>
                <p>{t.noRepoHint}</p>
                <div className="welcome-actions">
                  <button
                    type="button"
                    className="button primary"
                    onClick={() => void openRepository()}
                    disabled={busy}
                  >
                    <FolderIcon />
                    {t.openRepo}
                  </button>
                  <button
                    type="button"
                    className="button"
                    onClick={() => void initRepository()}
                    disabled={busy}
                  >
                    <PlusIcon />
                    {t.newRepo}
                  </button>
                </div>
              </div>
            </div>
          )}
        </main>
      </div>

      <footer className="footer">
        <div className="footer-left">
          {notice ? (
            <span
              className={`notice ${notice.kind}`}
              role={notice.kind === "error" ? "alert" : "status"}
            >
              {notice.text}
            </span>
          ) : (
            <span className="footer-muted mono">{repo?.path ?? "Volt Desktop"}</span>
          )}
        </div>
        <div className="footer-right">
          {busy ? (
            <span className="footer-muted" role="status">
              {t.working}
            </span>
          ) : null}
        </div>
      </footer>

      {viewer ? (
        <Viewer
          state={viewer}
          t={t}
          onClose={closeViewer}
          onError={(text) => setNotice({ kind: "error", text })}
        />
      ) : null}
    </div>
  );
}

export default App;
