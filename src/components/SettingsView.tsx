import { useState } from "react";
import type {
  AppSettings,
  ModelCatalogEntry,
  ModelDownloadProgress,
  TranscriptionMode,
  WorkerStatusInfo,
} from "../types";
import { InfoBar, KeycapCombo, SettingsCard, ToggleSwitch } from "./FluentControls";
import {
  BookIcon,
  ChipIcon,
  ClipboardIcon,
  CloudIcon,
  KeyboardIcon,
  KeyIcon,
} from "./Icons";

interface SettingsViewProps {
  settings: AppSettings;
  hasApiKey: boolean;
  models: ModelCatalogEntry[];
  downloadProgress: ModelDownloadProgress | null;
  workerStatus: WorkerStatusInfo;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onSaveApiKey: (apiKey: string) => Promise<void>;
  onClearApiKey: () => Promise<void>;
  onDownloadModel: (modelId: string) => Promise<void>;
  onDeleteModel: (modelId: string) => Promise<void>;
  onUnloadWorker: () => Promise<void>;
}

const MODE_OPTIONS: Array<{
  value: TranscriptionMode;
  shortLabel: string;
  description: string;
}> = [
  {
    value: "auto",
    shortLabel: "Auto",
    description:
      "Stream via Gemini Live (0 MB VRAM), fall back to unary cloud, then local Vulkan GPU.",
  },
  {
    value: "cloud",
    shortLabel: "Cloud",
    description: "Lowest latency (<500 ms) with 0 MB local VRAM usage.",
  },
  {
    value: "local",
    shortLabel: "Local GPU",
    description:
      "100% private offline inference via whisper-rs in an isolated auto-sleep worker.",
  },
];

function formatMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

export function SettingsView({
  settings,
  hasApiKey,
  models,
  downloadProgress,
  workerStatus,
  onSaveSettings,
  onSaveApiKey,
  onClearApiKey,
  onDownloadModel,
  onDeleteModel,
  onUnloadWorker,
}: SettingsViewProps) {
  const [mode, setMode] = useState<TranscriptionMode>(settings.mode);
  const [localModelId, setLocalModelId] = useState<string>(settings.localModelId);
  const [vocabText, setVocabText] = useState<string>(settings.customVocabulary.join("\n"));
  const [autoPaste, setAutoPaste] = useState<boolean>(settings.autoPaste);
  const [restoreClipboard, setRestoreClipboard] = useState<boolean>(settings.restoreClipboard);
  const [apiKeyInput, setApiKeyInput] = useState<string>("");
  const [feedback, setFeedback] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState<boolean>(false);

  const activeModeOption = MODE_OPTIONS.find((opt) => opt.value === mode) ?? MODE_OPTIONS[0];

  async function persistPreferences(overrides: Partial<AppSettings> = {}) {
    setSaving(true);
    setError(null);
    setFeedback(null);
    try {
      const customVocabulary = vocabText
        .split(/\r?\n|,/)
        .map((s) => s.trim())
        .filter(Boolean);
      await onSaveSettings({
        ...settings,
        mode,
        localModelId,
        customVocabulary,
        autoPaste,
        restoreClipboard,
        ...overrides,
      });
      setFeedback("Preferences saved.");
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  async function handleSavePreferences(event: React.FormEvent) {
    event.preventDefault();
    await persistPreferences();
  }

  async function handleSaveKey(event: React.FormEvent) {
    event.preventDefault();
    if (!apiKeyInput.trim()) {
      setError("Paste a Gemini API key before saving.");
      return;
    }
    setSaving(true);
    setError(null);
    setFeedback(null);
    try {
      await onSaveApiKey(apiKeyInput.trim());
      setApiKeyInput("");
      setFeedback("Gemini API key saved securely in Windows Credential Manager.");
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  async function handleClearKey() {
    setSaving(true);
    setError(null);
    setFeedback(null);
    try {
      await onClearApiKey();
      setFeedback("Gemini API key removed from Windows Credential Manager.");
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  }

  async function selectLocalModel(modelId: string) {
    setLocalModelId(modelId);
    try {
      await onSaveSettings({ ...settings, localModelId: modelId });
    } catch (err) {
      setError(String(err));
    }
  }

  async function triggerDownload(modelId: string) {
    setError(null);
    setFeedback(null);
    try {
      await onDownloadModel(modelId);
      setLocalModelId(modelId);
      await onSaveSettings({ ...settings, localModelId: modelId });
      setFeedback(`Model '${modelId}' downloaded and selected for offline Vulkan GPU dictation.`);
    } catch (err) {
      setError(String(err));
    }
  }

  async function triggerDelete(modelId: string) {
    setError(null);
    setFeedback(null);
    try {
      await onDeleteModel(modelId);
      setFeedback(`Removed local model '${modelId}'.`);
    } catch (err) {
      setError(String(err));
    }
  }

  return (
    <section className="page">
      <header className="page-header">
        <div>
          <h2>Settings</h2>
          <p className="page-subtitle">
            Configure transcription mode, offline Vulkan models, custom বাংলা + English
            vocabulary, and secure API credentials.
          </p>
        </div>
      </header>

      {feedback && (
        <InfoBar severity="success" message={feedback} onDismiss={() => setFeedback(null)} />
      )}
      {error && <InfoBar severity="error" message={error} onDismiss={() => setError(null)} />}

      <div className="section-group">
        <div className="section-label">Credentials</div>
        <form onSubmit={handleSaveKey}>
          <SettingsCard
            icon={<KeyIcon size={18} />}
            title="Gemini API Key"
            description={
              <>
                Stored in Windows Credential Manager under <code>com.enjin037.kotha</code> — never
                written to disk.
              </>
            }
            action={
              <span className={`pill-status ${hasApiKey ? "pill-status-ok" : "pill-status-muted"}`}>
                {hasApiKey ? "Stored securely" : "Not set"}
              </span>
            }
          >
            <div className="key-row">
              <input
                type="password"
                className="fluent-input"
                value={apiKeyInput}
                onChange={(e) => setApiKeyInput(e.target.value)}
                placeholder={
                  hasApiKey
                    ? "Enter a new key to replace existing…"
                    : "Paste your Gemini API key…"
                }
                autoComplete="off"
              />
              <button type="submit" className="btn btn-primary" disabled={saving}>
                Save Key
              </button>
              {hasApiKey && (
                <button
                  type="button"
                  className="btn btn-secondary"
                  onClick={handleClearKey}
                  disabled={saving}
                >
                  Clear
                </button>
              )}
            </div>
          </SettingsCard>
        </form>
      </div>

      <form className="section-group" onSubmit={handleSavePreferences}>
        <div className="section-label">Dictation &amp; Behavior</div>
        <div className="settings-stack">
          <SettingsCard
            icon={<CloudIcon size={18} />}
            title="Transcription Mode"
            description={activeModeOption.description}
            action={
              <div className="segmented" role="radiogroup" aria-label="Transcription Mode">
                {MODE_OPTIONS.map((opt) => (
                  <button
                    key={opt.value}
                    type="button"
                    role="radio"
                    aria-checked={mode === opt.value}
                    className={`segmented-btn ${mode === opt.value ? "active" : ""}`}
                    onClick={() => setMode(opt.value)}
                  >
                    {opt.shortLabel}
                  </button>
                ))}
              </div>
            }
          />

          <SettingsCard
            icon={<KeyboardIcon size={18} />}
            title="Global Dictation Hotkey"
            description="Works globally even when Kotha is minimized to the system tray."
            action={<KeycapCombo combo={settings.hotkey} />}
          />

          <SettingsCard
            icon={<ClipboardIcon size={18} />}
            title="Auto-paste Transcript"
            description="Paste finalized text into the active window using modifier-safe Ctrl+V."
            action={
              <ToggleSwitch
                checked={autoPaste}
                onChange={setAutoPaste}
                label="Auto-paste transcript"
              />
            }
          />

          <SettingsCard
            icon={<ClipboardIcon size={18} />}
            title="Restore Previous Clipboard"
            description="Restores text clipboards after pasting without overwriting images or files."
            action={
              <ToggleSwitch
                checked={restoreClipboard}
                onChange={setRestoreClipboard}
                disabled={!autoPaste}
                label="Restore previous clipboard"
              />
            }
          />

          <SettingsCard
            icon={<BookIcon size={18} />}
            title="Custom Vocabulary"
            description="Domain terms, names, and বাংলা + English words (one per line or comma-separated)."
            action={
              <button type="submit" className="btn btn-primary btn-sm" disabled={saving}>
                {saving ? "Saving…" : "Save Preferences"}
              </button>
            }
          >
            <textarea
              id="custom-vocab"
              className="fluent-textarea"
              rows={3}
              lang="bn"
              value={vocabText}
              onChange={(e) => setVocabText(e.target.value)}
              placeholder={"কথা\nঢাকা\nTauri\nWhisper"}
            />
          </SettingsCard>
        </div>
      </form>

      <div className="section-group">
        <div className="section-label">Local Offline Models (Vulkan GPU)</div>
        <SettingsCard
          icon={<ChipIcon size={18} />}
          title="Isolated Whisper Worker"
          description="Runs in a separate child process that auto-terminates after 5 minutes idle for 0 MB VRAM D3cold sleep."
          action={
            <div className="inline-actions">
              <span
                className={`pill-status ${
                  workerStatus.running ? "pill-status-ok" : "pill-status-muted"
                }`}
              >
                {workerStatus.running
                  ? `Active (${workerStatus.device ?? "gpu"})`
                  : "0 MB VRAM · Idle"}
              </span>
              {workerStatus.running && (
                <button
                  type="button"
                  className="btn btn-secondary btn-sm"
                  onClick={() => onUnloadWorker()}
                >
                  Unload
                </button>
              )}
            </div>
          }
        >
          <div className="model-list">
            {models.map((m) => {
              const isDownloading = downloadProgress?.modelId === m.id;
              const isSelected = localModelId === m.id;
              return (
                <div key={m.id} className={`model-row ${isSelected ? "selected" : ""}`}>
                  <label className="model-main">
                    <input
                      type="radio"
                      name="localModel"
                      value={m.id}
                      checked={isSelected}
                      onChange={() => selectLocalModel(m.id)}
                    />
                    <div className="model-info">
                      <div className="model-title">
                        <strong>{m.name}</strong>
                        <span className="muted small">{m.sizeLabel}</span>
                        {m.recommended && (
                          <span className="pill-status pill-status-accent">Recommended</span>
                        )}
                        {m.installed && (
                          <span className="pill-status pill-status-ok">Installed</span>
                        )}
                      </div>
                      <p className="muted small">{m.description}</p>
                      {isDownloading && downloadProgress && (
                        <div className="progress-wrap">
                          <div
                            className={`fluent-progress-track ${
                              downloadProgress.percent === null ? "indeterminate" : ""
                            }`}
                          >
                            <div
                              className="fluent-progress-fill"
                              style={
                                downloadProgress.percent !== null
                                  ? { width: `${downloadProgress.percent}%` }
                                  : undefined
                              }
                            />
                          </div>
                          <span className="muted small">
                            {formatMb(downloadProgress.downloadedBytes)}
                            {downloadProgress.totalBytes
                              ? ` / ${formatMb(downloadProgress.totalBytes)} (${
                                  downloadProgress.percent ?? 0
                                }%)`
                              : ""}
                          </span>
                        </div>
                      )}
                    </div>
                  </label>

                  <div className="model-actions">
                    {m.installed ? (
                      <button
                        type="button"
                        className="btn btn-secondary btn-sm"
                        onClick={() => triggerDelete(m.id)}
                        disabled={Boolean(downloadProgress)}
                      >
                        Delete
                      </button>
                    ) : m.downloadUrl ? (
                      <button
                        type="button"
                        className="btn btn-primary btn-sm"
                        onClick={() => triggerDownload(m.id)}
                        disabled={Boolean(downloadProgress)}
                      >
                        {isDownloading ? "Downloading…" : "Download"}
                      </button>
                    ) : (
                      <span className="muted small">Manual .bin</span>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </SettingsCard>
      </div>
    </section>
  );
}
