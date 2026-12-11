import { useCallback, useMemo, useState } from "react";
import type { ReactNode } from "react";
import { revealItemInDir } from "@tauri-apps/plugin-opener";
import type {
  AppStatus,
  GlobalConfig,
  Notice,
  SoundConfig,
} from "./types";
import type { Messages } from "./i18n";
import { CheckIcon, CopyIcon, FolderIcon, ReloadIcon } from "./icons";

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

interface SettingsProps {
  config: GlobalConfig;
  saved: GlobalConfig;
  status: AppStatus | null;
  t: Messages;
  onConfig: (next: GlobalConfig) => void;
  onSave: () => Promise<void>;
  onReload: () => Promise<void>;
  setNotice: (notice: Notice | null) => void;
}

export function Settings({
  config,
  saved,
  status,
  t,
  onConfig,
  onSave,
  onReload,
  setNotice,
}: SettingsProps) {
  const [saving, setSaving] = useState(false);
  const { copied, copy } = useCopy();
  const dirty = useMemo(
    () => JSON.stringify(config) !== JSON.stringify(saved),
    [config, saved],
  );

  const update = <K extends keyof GlobalConfig>(key: K, value: GlobalConfig[K]) => {
    onConfig({ ...config, [key]: value });
  };

  const updateSound = <K extends keyof SoundConfig>(key: K, value: SoundConfig[K]) => {
    onConfig({ ...config, sounds: { ...config.sounds, [key]: value } });
  };

  const save = async () => {
    setSaving(true);
    try {
      await onSave();
    } finally {
      setSaving(false);
    }
  };

  const reveal = async () => {
    if (!status) return;
    try {
      await revealItemInDir(status.configExists ? status.configPath : status.configDir);
    } catch (error) {
      setNotice({ kind: "error", text: String(error) });
    }
  };

  return (
    <div className="tab-body">
      <div className="panel-head">
        <div>
          <h1>{t.settingsTitle}</h1>
          <p>{t.settingsHint}</p>
        </div>
        <div className="head-actions">
          <span className={dirty ? "state-chip warn" : "state-chip"}>
            {dirty ? t.unsaved : t.upToDate}
          </span>
          <button
            type="button"
            className="button ghost"
            onClick={() => void onReload()}
            disabled={saving}
          >
            <ReloadIcon />
            {t.reload}
          </button>
          <button
            type="button"
            className="button primary"
            onClick={() => void save()}
            disabled={!dirty || saving}
          >
            {saving ? t.saving : t.save}
          </button>
        </div>
      </div>

      <div className="cols">
        <section className="column">
          <div className="section-head">
            <h2>{t.interface}</h2>
            <p>{t.interfaceHint}</p>
          </div>

          <div className="card">
            <Field label={t.language}>
              <div className="segmented" role="group" aria-label={t.language}>
                {(["en", "ru"] as const).map((value) => (
                  <button
                    key={value}
                    type="button"
                    className={`segment ${config.locale === value ? "is-active" : ""}`}
                    aria-pressed={config.locale === value}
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
                    onClick={() => onConfig({ ...config, ui: { ...config.ui, theme: option.value } })}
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
                  onConfig({ ...config, progress: { ...config.progress, enabled: value } })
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
            </div>
          </div>

          <div className="card about">
            <p>
              {t.about} <code className="mono">~/.voltconfig/desktop.toml</code>. {t.aboutTail}
            </p>
          </div>
        </aside>
      </div>
    </div>
  );
}
