import { useEffect, useState } from "react";
import type {
  AppSettings,
  GpuBackend,
  ModelCatalogEntry,
  ModelDownloadProgress,
  TranscriptionMode,
  WorkerStatusInfo,
} from "../types";
import { STAGE_QUOTES, formatHotkeyLabel } from "../utils";
import { InfoBar } from "./InfoBar";

const ENGINE_OPTIONS: Array<{ value: TranscriptionMode; label: string; hint: string }> = [
  { value: "auto", label: "auto", hint: "gemini live → unary → local gpu" },
  { value: "cloud", label: "cloud", hint: "gemini-transcribe-live-1 · 0 mb vram" },
  { value: "local", label: "local gpu", hint: "offline whisper-rs · vulkan / cuda" },
];

const GPU_BACKEND_OPTIONS: Array<{ value: GpuBackend; label: string; hint: string }> = [
  { value: "vulkan", label: "vulkan", hint: "vulkan gpu backend (amd / intel / nvidia)" },
  { value: "cuda", label: "cuda (nvidia)", hint: "nvidia cuda backend" },
];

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

function formatMb(bytes: number): string {
  return `${(bytes / (1024 * 1024)).toFixed(1)} mb`;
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
  const [editingKey, setEditingKey] = useState<boolean>(false);
  const [editingVocab, setEditingVocab] = useState<boolean>(false);

  useEffect(() => {
    if (hasApiKey) {
      setEditingKey(false);
    }
  }, [hasApiKey]);

  const [apiKeyInput, setApiKeyInput] = useState<string>("");
  const [vocabText, setVocabText] = useState<string>(settings.customVocabulary.join("\n"));
  const [feedback, setFeedback] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [saving, setSaving] = useState<boolean>(false);

  async function patchSettings(partial: Partial<AppSettings>, toast?: string) {
    setSaving(true);
    setError(null);
    if (toast) setFeedback(null);
    try {
      await onSaveSettings({ ...settings, ...partial });
      if (toast) setFeedback(toast);
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setSaving(false);
    }
  }

  async function handleSaveKey(event: React.FormEvent) {
    event.preventDefault();
    if (!apiKeyInput.trim()) {
      setError("paste a gemini api key before saving.");
      return;
    }
    setSaving(true);
    setError(null);
    setFeedback(null);
    try {
      await onSaveApiKey(apiKeyInput.trim());
      setApiKeyInput("");
      setEditingKey(false);
      setFeedback("gemini api key saved in windows credential manager.");
    } catch (err) {
      setError(String(err).toLowerCase());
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
      setEditingKey(true);
      setFeedback("gemini api key removed from windows credential manager.");
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setSaving(false);
    }
  }

  async function handleSaveVocab(event: React.FormEvent) {
    event.preventDefault();
    const customVocabulary = vocabText
      .split(/\r?\n|,/)
      .map((s) => s.trim())
      .filter(Boolean);
    await patchSettings({ customVocabulary }, "custom vocabulary updated.");
    setEditingVocab(false);
  }

  async function triggerDownload(modelId: string) {
    setError(null);
    setFeedback(null);
    try {
      await onDownloadModel(modelId);
      await onSaveSettings({ ...settings, localModelId: modelId });
      setFeedback(`model '${modelId}' downloaded and active for ${settings.gpuBackend} gpu dictation.`);
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function triggerDelete(modelId: string) {
    setError(null);
    setFeedback(null);
    try {
      await onDeleteModel(modelId);
      setFeedback(`removed local model '${modelId}'.`);
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  return (
    <section className="editorial-section">
      <h2 className="editorial-subhead">
        <span className="ink-strong">{STAGE_QUOTES.settings.lead}</span>{" "}
        <span className="ink-muted">{STAGE_QUOTES.settings.rest}</span>
      </h2>

      {feedback && (
        <InfoBar severity="success" message={feedback} onDismiss={() => setFeedback(null)} />
      )}
      {error && <InfoBar severity="error" message={error} onDismiss={() => setError(null)} />}

      <div className="editorial-rows">
        {/* Row 0: Transcription Engine Mode */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">transcription engine</div>
              <div className="editorial-row-desc">
                choose live cloud streaming (0 mb vram), offline local gpu, or automatic fallback.
              </div>
            </div>
            <div className="editorial-row-actions">
              {ENGINE_OPTIONS.map((opt) => (
                <button
                  key={opt.value}
                  type="button"
                  className={`tactile-chip chip-sm ${settings.mode === opt.value ? "is-active" : ""}`}
                  onClick={() => patchSettings({ mode: opt.value })}
                  disabled={saving}
                  title={opt.hint}
                >
                  {opt.label}
                </button>
              ))}
            </div>
          </div>
        </div>

        {/* Row 1: Gemini API Key */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">gemini api key</div>
              <div className="editorial-row-desc">
                stored under <code>com.enjin037.kotha</code> in windows credential manager — never
                written to disk.
              </div>
            </div>
            <div className="editorial-row-actions">
              <span className={`accent-tag ${hasApiKey ? "tag-lilac" : "tag-muted"}`}>
                {hasApiKey ? "stored securely" : "not set"}
              </span>
              <button
                type="button"
                className="tactile-chip chip-sm"
                onClick={() => setEditingKey((v) => !v)}
              >
                {editingKey ? "close" : hasApiKey ? "replace key" : "add key"}
              </button>
              {hasApiKey && (
                <button
                  type="button"
                  className="tactile-chip chip-sm"
                  onClick={handleClearKey}
                  disabled={saving}
                >
                  clear
                </button>
              )}
            </div>
          </div>

          {editingKey && (
            <form className="inline-disclosure" onSubmit={handleSaveKey}>
              <input
                type="password"
                className="editorial-input"
                value={apiKeyInput}
                onChange={(e) => setApiKeyInput(e.target.value)}
                placeholder="paste your gemini api key…"
                autoComplete="off"
              />
              <button
                type="submit"
                className="cta-pill cta-pill-primary cta-pill-sm"
                disabled={saving}
              >
                save key
              </button>
            </form>
          )}
        </div>

        {/* Row 2: Instant Behavior Chips */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">delivery &amp; shortcut</div>
              <div className="editorial-row-desc">
                modifier-safe ctrl+v delivery that never clobbers images or files on your clipboard.
              </div>
            </div>
            <div className="editorial-row-actions">
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.autoPaste ? "is-active" : ""}`}
                onClick={() => patchSettings({ autoPaste: !settings.autoPaste })}
                disabled={saving}
              >
                auto-paste · {settings.autoPaste ? "on" : "off"}
              </button>
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.restoreClipboard ? "is-active" : ""}`}
                onClick={() => patchSettings({ restoreClipboard: !settings.restoreClipboard })}
                disabled={saving || !settings.autoPaste}
              >
                restore clipboard · {settings.restoreClipboard ? "on" : "off"}
              </button>
              <span className="mono-chip mono-chip-sm">{formatHotkeyLabel(settings.hotkey)}</span>
            </div>
          </div>
        </div>

        {/* Row 3: Custom Vocabulary */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">custom vocabulary</div>
              <div className="editorial-row-desc">
                names, domain jargon, and বাংলা + english code-switching terms.
              </div>
            </div>
            <div className="editorial-row-actions">
              <span className="mono-caption">{settings.customVocabulary.length} terms</span>
              <button
                type="button"
                className="tactile-chip chip-sm"
                onClick={() => {
                  setVocabText(settings.customVocabulary.join("\n"));
                  setEditingVocab((v) => !v);
                }}
              >
                {editingVocab ? "cancel" : "edit"}
              </button>
            </div>
          </div>

          {!editingVocab && settings.customVocabulary.length > 0 && (
            <div className="vocab-preview-chips" lang="bn">
              {settings.customVocabulary.slice(0, 12).map((term) => (
                <span key={term} className="vocab-pill">
                  {term}
                </span>
              ))}
              {settings.customVocabulary.length > 12 && (
                <span className="mono-caption">+{settings.customVocabulary.length - 12} more</span>
              )}
            </div>
          )}

          {editingVocab && (
            <form className="inline-disclosure-col" onSubmit={handleSaveVocab}>
              <textarea
                className="editorial-textarea"
                rows={3}
                lang="bn"
                value={vocabText}
                onChange={(e) => setVocabText(e.target.value)}
                placeholder={"কথা\nঢাকা\ntauri\nwhisper"}
              />
              <div className="disclosure-footer">
                <span className="mono-caption">one term per line or comma-separated</span>
                <button
                  type="submit"
                  className="cta-pill cta-pill-primary cta-pill-sm"
                  disabled={saving}
                >
                  save vocabulary
                </button>
              </div>
            </form>
          )}
        </div>

        {/* Row 4: Local Offline GPU Models */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">
                local offline models · {settings.gpuBackend === "cuda" ? "cuda (nvidia)" : "vulkan gpu"}
              </div>
              <div className="editorial-row-desc">
                pre-warms on dictation start for instant responses and terminates after 5 minutes
                idle so optimus dgpus return to d3cold sleep.
              </div>
            </div>
            <div className="editorial-row-actions">
              <div className="editorial-row-actions" role="radiogroup" aria-label="gpu backend">
                {GPU_BACKEND_OPTIONS.map((opt) => {
                  const isActive =
                    opt.value === "cuda"
                      ? settings.gpuBackend === "cuda"
                      : settings.gpuBackend !== "cuda";
                  return (
                    <button
                      key={opt.value}
                      type="button"
                      role="radio"
                      aria-checked={isActive}
                      className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                      onClick={() => patchSettings({ gpuBackend: opt.value })}
                      disabled={Boolean(downloadProgress) || saving}
                      title={opt.hint}
                    >
                      {opt.label}
                    </button>
                  );
                })}
              </div>
              <span className="chip-divider" aria-hidden="true" />
              <span className={`accent-tag ${workerStatus.running ? "tag-lilac" : "tag-muted"}`}>
                {workerStatus.running
                  ? `active (${(workerStatus.device ?? "gpu").toLowerCase()})`
                  : "0 mb vram · idle"}
              </span>
              {workerStatus.running && (
                <button
                  type="button"
                  className="tactile-chip chip-sm"
                  onClick={() => onUnloadWorker()}
                >
                  unload gpu
                </button>
              )}
            </div>
          </div>

          <div className="model-grid">
            {models.map((m) => {
              const isDownloading = downloadProgress?.modelId === m.id;
              const isSelected = settings.localModelId === m.id;
              return (
                <div
                  key={m.id}
                  className={`model-card ${isSelected ? "is-selected" : ""} ${
                    isDownloading ? "is-downloading" : ""
                  }`}
                  onClick={() => patchSettings({ localModelId: m.id })}
                  role="button"
                  tabIndex={0}
                  onKeyDown={(e) => {
                    if (e.key === "Enter" || e.key === " ") {
                      e.preventDefault();
                      patchSettings({ localModelId: m.id });
                    }
                  }}
                >
                  <div className="model-card-top">
                    <div className="model-card-name">{m.name.toLowerCase()}</div>
                    <span className="mono-caption">{m.sizeLabel.toLowerCase()}</span>
                  </div>

                  <p className="model-card-desc">{m.description.toLowerCase()}</p>

                  {isDownloading && downloadProgress && (
                    <span className="mono-caption">
                      {formatMb(downloadProgress.downloadedBytes)}
                      {downloadProgress.totalBytes
                        ? ` / ${formatMb(downloadProgress.totalBytes)}`
                        : ""}
                    </span>
                  )}

                  <div className="model-card-footer" onClick={(e) => e.stopPropagation()}>
                    <div className="model-card-tags">
                      <span className="accent-tag tag-muted">
                        {m.role === "codeSwitch"
                          ? "bangla + english"
                          : m.role === "banglaOnly"
                            ? "bangla only"
                            : "english only"}
                      </span>
                      {m.engine === "gemma4Audio" && (
                        <span className="accent-tag tag-lilac">speech-llm</span>
                      )}
                      {m.engine === "dualPassWhisperLlama" && (
                        <span className="accent-tag tag-lilac">dual-pass + llm</span>
                      )}
                      {!m.supportsTimestamps && (
                        <span className="accent-tag tag-muted">dictation only</span>
                      )}
                      {m.recommended && <span className="accent-tag tag-lilac">recommended</span>}
                      {m.installed && <span className="accent-tag tag-sun">installed</span>}
                    </div>

                    {m.installed ? (
                      <button
                        type="button"
                        className="tactile-chip chip-sm"
                        onClick={() => triggerDelete(m.id)}
                        disabled={Boolean(downloadProgress)}
                      >
                        delete
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="tactile-chip chip-sm is-active"
                        onClick={() => triggerDownload(m.id)}
                        disabled={Boolean(downloadProgress)}
                      >
                        {isDownloading ? "downloading…" : "download"}
                      </button>
                    )}
                  </div>

                  {isDownloading && downloadProgress && (
                    <div
                      className={`model-card-bottom-progress ${
                        downloadProgress.percent === null ? "is-indeterminate" : ""
                      }`}
                      aria-hidden="true"
                    >
                      <div
                        className="model-card-bottom-progress-fill"
                        style={
                          downloadProgress.percent !== null
                            ? { transform: `scaleX(${downloadProgress.percent / 100})` }
                            : undefined
                        }
                      />
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </section>
  );
}
