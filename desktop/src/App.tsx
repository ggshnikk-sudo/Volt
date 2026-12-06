import { useCallback, useEffect, useMemo, useState } from "react";
import type { ReactNode } from "react";
import { invoke } from "@tauri-apps/api/core";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import "./App.css";

type Locale = "en" | "ru";

interface UiConfig {
  theme: string;
  show_help: boolean;
}

interface SoundConfig {
  enabled: boolean;
  volume: number;
  on_success: boolean;
  on_error: boolean;
  success_file: string;
  error_file: string;
}

interface ProgressConfig {
  enabled: boolean;
}

interface GlobalConfig {
  locale: Locale;
  ui: UiConfig;
  sounds: SoundConfig;
  progress: ProgressConfig;
}

interface AppStatus {
  app: string;
  version: string;
  platform: string;
  configDir: string;
  configPath: string;
  configExists: boolean;
  usesDefaults: boolean;
}

const messages = {
  en: {
    subtitle: "Desktop client for Volt version control",
    interface: "Interface",
    interfaceHint: "Language and theme apply to this window only.",
    language: "Language",
    english: "English",
    russian: "Русский",
    theme: "Theme",
    themeDark: "Dark",
    themeLight: "Light",
    sounds: "Sounds",
    soundsHint: "Completion and failure cues. Terminal Volt reads the same keys from its own file.",
    soundsEnabled: "Play sounds",
    enabled: "Enabled",
    volume: "Volume",
    successSound: "On success",
    errorSound: "On error",
    successFile: "Custom success WAV",
    errorFile: "Custom error WAV",
    filePlaceholder: "Optional path, empty uses the bundled WAV",
    storage: "Progress",
    storageHint: "Live progress reporting for long running operations.",
    progressEnabled: "Show live progress",
    runtime: "Runtime",
    runtimeHint: "Where this client keeps its settings.",
    appVersion: "Desktop version",
    platform: "Platform",
    configFile: "Settings file",
    configDir: "Settings folder",
    state: "State",
    stateCustom: "Custom settings",
    stateDefaults: "Built-in defaults",
    reveal: "Reveal file",
    revealFolder: "Open folder",
    copy: "Copy",
    copied: "Copied",
    reload: "Reload from disk",
    save: "Save settings",
    saving: "Saving…",
    saved: "Saved",
    unsaved: "Unsaved changes",
    upToDate: "Everything saved",
    saveFailed: "Could not save settings",
    loadFailed: "Could not load settings",
    about: "Settings live in",
    aboutTail:
      "The terminal client keeps its own config.toml in the same folder, so the two products never overwrite each other.",
    footerSeparate: "Separate config file",
  },
  ru: {
    subtitle: "Desktop-клиент системы контроля версий Volt",
    interface: "Интерфейс",
    interfaceHint: "Язык и тема применяются только к этому окну.",
    language: "Язык",
    english: "English",
    russian: "Русский",
    theme: "Тема",
    themeDark: "Тёмная",
    themeLight: "Светлая",
    sounds: "Звуки",
    soundsHint: "Сигналы завершения и ошибок. Терминальный Volt читает те же ключи из своего файла.",
    soundsEnabled: "Включить звуки",
    enabled: "Включено",
    volume: "Громкость",
    successSound: "При успехе",
    errorSound: "При ошибке",
    successFile: "Свой WAV для успеха",
    errorFile: "Свой WAV для ошибки",
    filePlaceholder: "Необязательный путь; пусто — встроенный WAV",
    storage: "Прогресс",
    storageHint: "Живой прогресс для долгих операций.",
    progressEnabled: "Показывать прогресс",
    runtime: "Среда",
    runtimeHint: "Где этот клиент хранит настройки.",
    appVersion: "Версия desktop",
    platform: "Платформа",
    configFile: "Файл настроек",
    configDir: "Каталог настроек",
    state: "Состояние",
    stateCustom: "Свои настройки",
    stateDefaults: "Встроенные значения",
    reveal: "Показать файл",
    revealFolder: "Открыть каталог",
    copy: "Копировать",
    copied: "Скопировано",
    reload: "Перечитать с диска",
    save: "Сохранить настройки",
    saving: "Сохранение…",
    saved: "Сохранено",
    unsaved: "Есть несохранённые изменения",
    upToDate: "Всё сохранено",
    saveFailed: "Не удалось сохранить настройки",
    loadFailed: "Не удалось загрузить настройки",
    about: "Настройки лежат в",
    aboutTail:
      "Терминальный клиент держит свой config.toml в том же каталоге, поэтому продукты не перезаписывают файлы друг друга.",
    footerSeparate: "Отдельный файл настроек",
  },
} as const;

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

function BoltMark() {
  return (
    <svg className="bolt" viewBox="0 0 256 256" aria-hidden="true">
      <path d="M148 30L70 142h54l-14 84 78-116h-54z" fill="currentColor" />
      <path d="M140 30h56l-28 42z" fill="currentColor" opacity="0.45" />
    </svg>
  );
}

function Field({
  label,
  hint,
  children,
}: {
  label: string;
  hint?: string;
  children: ReactNode;
}) {
  return (
    <div className="field">
      <div className="field-label">
        <span>{label}</span>
        {hint ? <span className="field-hint">{hint}</span> : null}
      </div>
      <div className="field-control">{children}</div>
    </div>
  );
}

function Toggle({
  checked,
  onChange,
  label,
}: {
  checked: boolean;
  onChange: (value: boolean) => void;
  label: string;
}) {
  return (
    <label className="toggle">
      <input
        type="checkbox"
        checked={checked}
        onChange={(event) => onChange(event.target.checked)}
      />
      <span className="toggle-track" aria-hidden="true">
        <span className="toggle-thumb" />
      </span>
      <span className="toggle-text">{label}</span>
    </label>
  );
}

function useCopy() {
  const [copied, setCopied] = useState<string | null>(null);

  const copy = useCallback(async (key: string, value: string) => {
    try {
      await navigator.clipboard.writeText(value);
      setCopied(key);
      window.setTimeout(() => setCopied((current) => (current === key ? null : current)), 1600);
    } catch {
      setCopied(null);
    }
  }, []);

  return { copied, copy };
}

function App() {
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [config, setConfig] = useState<GlobalConfig>(defaultConfig);
  const [saved, setSaved] = useState<GlobalConfig>(defaultConfig);
  const [loading, setLoading] = useState(true);
  const [saving, setSaving] = useState(false);
  const [notice, setNotice] = useState<{ kind: "ok" | "error"; text: string } | null>(null);
  const { copied, copy } = useCopy();

  const locale = config.locale;
  const t = messages[locale];
  const dirty = useMemo(
    () => JSON.stringify(config) !== JSON.stringify(saved),
    [config, saved],
  );

  const refreshStatus = useCallback(async () => {
    const next = await invoke<AppStatus>("app_status");
    setStatus(next);
    return next;
  }, []);

  const load = useCallback(async () => {
    setLoading(true);
    try {
      const [nextStatus, nextConfig] = await Promise.all([
        refreshStatus(),
        invoke<GlobalConfig>("load_config"),
      ]);
      setConfig(nextConfig);
      setSaved(nextConfig);
      setNotice(
        nextStatus.usesDefaults
          ? { kind: "ok", text: messages[nextConfig.locale].stateDefaults }
          : null,
      );
    } catch (error) {
      setNotice({ kind: "error", text: `${messages[locale].loadFailed}: ${String(error)}` });
    } finally {
      setLoading(false);
    }
  }, [locale, refreshStatus]);

  useEffect(() => {
    void load();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    document.documentElement.dataset.theme =
      config.ui.theme === "volt-light" ? "light" : "dark";
  }, [config.ui.theme]);

  const save = useCallback(async () => {
    setSaving(true);
    setNotice(null);
    try {
      await invoke<string>("save_config", { config });
      setSaved(config);
      await refreshStatus();
      setNotice({ kind: "ok", text: t.saved });
    } catch (error) {
      setNotice({ kind: "error", text: `${t.saveFailed}: ${String(error)}` });
    } finally {
      setSaving(false);
    }
  }, [config, refreshStatus, t.saved, t.saveFailed]);

  const reveal = useCallback(async () => {
    if (!status) return;
    try {
      await revealItemInDir(status.configExists ? status.configPath : status.configDir);
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    }
  }, [status]);

  const update = <K extends keyof GlobalConfig>(key: K, value: GlobalConfig[K]) => {
    setConfig((current) => ({ ...current, [key]: value }));
  };

  const updateSound = <K extends keyof SoundConfig>(key: K, value: SoundConfig[K]) => {
    setConfig((current) => ({
      ...current,
      sounds: { ...current.sounds, [key]: value },
    }));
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
          {status ? <span className="chip mono">v{status.version}</span> : null}
          <span className={`status-dot ${dirty ? "is-dirty" : "is-clean"}`} aria-hidden="true" />
          <span className="status-text">{dirty ? t.unsaved : t.upToDate}</span>
        </div>
      </header>

      <main className="content">
        <section className="column">
          <div className="section-head">
            <h1>{t.interface}</h1>
            <p>{t.interfaceHint}</p>
          </div>

          <div className="card">
            <Field label={t.language}>
              <div className="segmented" role="group" aria-label={t.language}>
                {(["en", "ru"] as const).map((value) => (
                  <button
                    key={value}
                    type="button"
                    className={`segment ${locale === value ? "is-active" : ""}`}
                    aria-pressed={locale === value}
                    onClick={() => update("locale", value)}
                  >
                    {value === "en" ? t.english : t.russian}
                  </button>
                ))}
              </div>
            </Field>

            <Field label={t.theme}>
              <div className="segmented" role="group" aria-label={t.theme}>
                {[
                  { value: "volt-dark", label: t.themeDark },
                  { value: "volt-light", label: t.themeLight },
                ].map((option) => (
                  <button
                    key={option.value}
                    type="button"
                    className={`segment ${config.ui.theme === option.value ? "is-active" : ""}`}
                    aria-pressed={config.ui.theme === option.value}
                    onClick={() =>
                      setConfig((current) => ({
                        ...current,
                        ui: { ...current.ui, theme: option.value },
                      }))
                    }
                  >
                    {option.label}
                  </button>
                ))}
              </div>
            </Field>
          </div>

          <div className="section-head">
            <h2>{t.sounds}</h2>
            <p>{t.soundsHint}</p>
          </div>

          <div className="card">
            <Field label={t.soundsEnabled}>
              <Toggle
                checked={config.sounds.enabled}
                onChange={(value) => updateSound("enabled", value)}
                label={t.enabled}
              />
            </Field>

            <Field label={t.volume}>
              <div className="slider-row">
                <input
                  type="range"
                  min={0}
                  max={100}
                  step={1}
                  value={config.sounds.volume}
                  onChange={(event) => updateSound("volume", Number(event.target.value))}
                  aria-label={t.volume}
                  className="slider"
                />
                <span className="slider-value mono">{config.sounds.volume}</span>
              </div>
            </Field>

            <div className="field">
              <div className="field-label">
                <span>{t.successSound}</span>
              </div>
              <div className="field-control stack">
                <Toggle
                  checked={config.sounds.on_success}
                  onChange={(value) => updateSound("on_success", value)}
                  label={t.enabled}
                />
                <input
                  className="text-input mono"
                  type="text"
                  value={config.sounds.success_file}
                  placeholder={t.filePlaceholder}
                  onChange={(event) => updateSound("success_file", event.target.value)}
                  aria-label={t.successFile}
                />
              </div>
            </div>

            <div className="field">
              <div className="field-label">
                <span>{t.errorSound}</span>
              </div>
              <div className="field-control stack">
                <Toggle
                  checked={config.sounds.on_error}
                  onChange={(value) => updateSound("on_error", value)}
                  label={t.enabled}
                />
                <input
                  className="text-input mono"
                  type="text"
                  value={config.sounds.error_file}
                  placeholder={t.filePlaceholder}
                  onChange={(event) => updateSound("error_file", event.target.value)}
                  aria-label={t.errorFile}
                />
              </div>
            </div>
          </div>

          <div className="section-head">
            <h2>{t.storage}</h2>
            <p>{t.storageHint}</p>
          </div>

          <div className="card">
            <Field label={t.progressEnabled}>
              <Toggle
                checked={config.progress.enabled}
                onChange={(value) =>
                  setConfig((current) => ({
                    ...current,
                    progress: { ...current.progress, enabled: value },
                  }))
                }
                label={t.enabled}
              />
            </Field>
          </div>
        </section>

        <aside className="column side">
          <div className="section-head">
            <h2>{t.runtime}</h2>
            <p>{t.runtimeHint}</p>
          </div>

          <div className="card runtime">
            <div className="runtime-row">
              <span className="runtime-label">{t.appVersion}</span>
              <span className="mono">{status ? `v${status.version}` : "…"}</span>
            </div>
            <div className="runtime-row">
              <span className="runtime-label">{t.platform}</span>
              <span className="mono">{status?.platform ?? "…"}</span>
            </div>
            <div className="runtime-row">
              <span className="runtime-label">{t.state}</span>
              <span className={status?.configExists ? "state-chip custom" : "state-chip"}>
                {status?.configExists ? t.stateCustom : t.stateDefaults}
              </span>
            </div>

            <div className="path-block">
              <span className="runtime-label">{t.configFile}</span>
              <div className="path-line">
                <code title={status?.configPath}>{status?.configPath ?? "…"}</code>
                <button
                  type="button"
                  className="icon-button"
                  title={t.copy}
                  aria-label={t.copy}
                  disabled={!status}
                  onClick={() => status && void copy("file", status.configPath)}
                >
                  {copied === "file" ? <CheckIcon /> : <CopyIcon />}
                </button>
              </div>
            </div>

            <div className="path-block">
              <span className="runtime-label">{t.configDir}</span>
              <div className="path-line">
                <code title={status?.configDir}>{status?.configDir ?? "…"}</code>
                <button
                  type="button"
                  className="icon-button"
                  title={t.copy}
                  aria-label={t.copy}
                  disabled={!status}
                  onClick={() => status && void copy("dir", status.configDir)}
                >
                  {copied === "dir" ? <CheckIcon /> : <CopyIcon />}
                </button>
              </div>
            </div>

            <div className="runtime-actions">
              <button type="button" className="button ghost" onClick={() => void reveal()}>
                <FolderIcon />
                {status?.configExists ? t.reveal : t.revealFolder}
              </button>
              <button
                type="button"
                className="button ghost"
                onClick={() => void load()}
                disabled={loading || saving}
              >
                <ReloadIcon />
                {t.reload}
              </button>
            </div>
          </div>

          <div className="card about">
            <p>
              {t.about} <code className="mono">~/.voltconfig/desktop.toml</code>. {t.aboutTail}
            </p>
          </div>
        </aside>
      </main>

      <footer className="footer">
        <div className="footer-left">
          <span className="footer-badge">{t.footerSeparate}</span>
          {notice ? (
            <span className={`notice ${notice.kind}`}>{notice.text}</span>
          ) : (
            <span className="footer-muted mono">{status?.configPath ?? ""}</span>
          )}
        </div>
        <button
          type="button"
          className="button primary"
          onClick={() => void save()}
          disabled={!dirty || saving || loading}
        >
          {saving ? t.saving : t.save}
        </button>
      </footer>
    </div>
  );
}

function CopyIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <rect x="5.5" y="5.5" width="8" height="8" rx="1.5" />
      <path d="M10.5 5.5V4a1.5 1.5 0 0 0-1.5-1.5H4A1.5 1.5 0 0 0 2.5 4v5A1.5 1.5 0 0 0 4 10.5h1.5" />
    </svg>
  );
}

function CheckIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path d="M3 8.5 6.2 12 13 4.5" />
    </svg>
  );
}

function FolderIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path d="M2 4.5A1.5 1.5 0 0 1 3.5 3h2.7l1.3 1.5h5A1.5 1.5 0 0 1 14 6v6a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 2 12z" />
    </svg>
  );
}

function ReloadIcon() {
  return (
    <svg viewBox="0 0 16 16" aria-hidden="true">
      <path d="M13 8a5 5 0 1 1-1.5-3.6" />
      <path d="M13 2.5V5.5H10" />
    </svg>
  );
}

export default App;
