import { useEffect, useState } from "react";
import type {
  AppSettings,
  ModelCatalogEntry,
  ModelDownloadProgress,
  TranscriptionMode,
  WorkerStatusInfo,
} from "../types";
import { InfoBar } from "./InfoBar";

const ENGINE_OPTIONS: Array<{ value: TranscriptionMode; label: string; hint: string }> = [
  { value: "auto", label: "Auto", hint: "Gemini Live → Unary → Local Vulkan" },
  { value: "cloud", label: "Cloud", hint: "gemini-transcribe-live-1 · 0 MB VRAM" },
  { value: "local", label: "Local GPU", hint: "Offline whisper-rs · Vulkan" },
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
      setError(String(err));
    } finally {
      setSaving(false);
    }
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
      setEditingKey(false);
      setFeedback("Gemini API key saved in Windows Credential Manager.");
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
      setEditingKey(true);
      setFeedback("Gemini API key removed from Windows Credential Manager.");
    } catch (err) {
      setError(String(err));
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
    await patchSettings({ customVocabulary }, "Custom vocabulary updated.");
    setEditingVocab(false);
  }

  async function triggerDownload(modelId: string) {
    setError(null);
    setFeedback(null);
    try {
      await onDownloadModel(modelId);
      await onSaveSettings({ ...settings, localModelId: modelId });
      setFeedback(`Model '${modelId}' downloaded and active for Vulkan GPU dictation.`);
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
    <section className="editorial-section">
      <div className="section-eyebrow">
        <span className="eyebrow-num">03</span>
        <span>Preferences &amp; Models</span>
      </div>

      <h2 className="editorial-subhead">
        <span className="ink-strong">Quietly configured.</span>{" "}
        <span className="ink-muted">
          Tap any chip to toggle instantly. Credentials live in Windows Credential Manager.
        </span>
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
              <div className="editorial-row-title">Transcription Engine</div>
              <div className="editorial-row-desc">
                Choose live cloud streaming (0 MB VRAM), offline Vulkan GPU, or automatic fallback.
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
              <div className="editorial-row-title">Gemini API Key</div>
              <div className="editorial-row-desc">
                Stored under <code>com.enjin037.kotha</code> in Windows Credential Manager — never
                written to disk.
              </div>
            </div>
            <div className="editorial-row-actions">
              <span className={`accent-tag ${hasApiKey ? "tag-lilac" : "tag-muted"}`}>
                {hasApiKey ? "Stored securely" : "Not set"}
              </span>
              <button
                type="button"
                className="tactile-chip chip-sm"
                onClick={() => setEditingKey((v) => !v)}
              >
                {editingKey ? "Close" : hasApiKey ? "Replace Key" : "Add Key"}
              </button>
              {hasApiKey && (
                <button
                  type="button"
                  className="tactile-chip chip-sm"
                  onClick={handleClearKey}
                  disabled={saving}
                >
                  Clear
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
                placeholder="Paste your Gemini API key…"
                autoComplete="off"
              />
              <button
                type="submit"
                className="cta-pill cta-pill-primary cta-pill-sm"
                disabled={saving}
              >
                Save Key
              </button>
            </form>
          )}
        </div>

        {/* Row 2: Instant Behavior Chips */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">Delivery &amp; Shortcut</div>
              <div className="editorial-row-desc">
                Modifier-safe Ctrl+V delivery that never clobbers images or files on your clipboard.
              </div>
            </div>
            <div className="editorial-row-actions">
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.autoPaste ? "is-active" : ""}`}
                onClick={() => patchSettings({ autoPaste: !settings.autoPaste })}
                disabled={saving}
              >
                Auto-Paste · {settings.autoPaste ? "On" : "Off"}
              </button>
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.restoreClipboard ? "is-active" : ""}`}
                onClick={() => patchSettings({ restoreClipboard: !settings.restoreClipboard })}
                disabled={saving || !settings.autoPaste}
              >
                Restore Clipboard · {settings.restoreClipboard ? "On" : "Off"}
              </button>
              <span className="mono-chip mono-chip-sm">{settings.hotkey}</span>
            </div>
          </div>
        </div>

        {/* Row 3: Custom Vocabulary */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">Custom Vocabulary</div>
              <div className="editorial-row-desc">
                Names, domain jargon, and বাংলা + English code-switching terms.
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
                {editingVocab ? "Cancel" : "Edit"}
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
                placeholder={"কথা\nঢাকা\nTauri\nWhisper"}
              />
              <div className="disclosure-footer">
                <span className="mono-caption">One term per line or comma-separated</span>
                <button
                  type="submit"
                  className="cta-pill cta-pill-primary cta-pill-sm"
                  disabled={saving}
                >
                  Save Vocabulary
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
                Local Offline Models · {settings.gpuBackend === "cuda" ? "CUDA (NVIDIA)" : "Vulkan GPU"}
              </div>
              <div className="editorial-row-desc">
                Pre-warms on dictation start for instant responses and terminates after 5 minutes
                idle so Optimus dGPUs return to D3cold sleep.
              </div>
            </div>
            <div className="editorial-row-actions">
              <div className="segmented-control" role="radiogroup" aria-label="GPU Backend">
                <button
                  type="button"
                  role="radio"
                  aria-checked={settings.gpuBackend !== "cuda"}
                  className={`segmented-option ${settings.gpuBackend !== "cuda" ? "is-active" : ""}`}
                  onClick={() => patchSettings({ gpuBackend: "vulkan" })}
                  disabled={Boolean(downloadProgress)}
                >
                  Vulkan
                </button>
                <button
                  type="button"
                  role="radio"
                  aria-checked={settings.gpuBackend === "cuda"}
                  className={`segmented-option ${settings.gpuBackend === "cuda" ? "is-active" : ""}`}
                  onClick={() => patchSettings({ gpuBackend: "cuda" })}
                  disabled={Boolean(downloadProgress)}
                >
                  CUDA (NVIDIA)
                </button>
              </div>
              <span className={`accent-tag ${workerStatus.running ? "tag-lilac" : "tag-muted"}`}>
                {workerStatus.running
                  ? `Active (${workerStatus.device ?? "gpu"})`
                  : "0 MB VRAM · Idle"}
              </span>
              {workerStatus.running && (
                <button
                  type="button"
                  className="tactile-chip chip-sm"
                  onClick={() => onUnloadWorker()}
                >
                  Unload GPU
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
                  className={`model-card ${isSelected ? "is-selected" : ""}`}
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
                    <div className="model-card-name">{m.name}</div>
                    <span className="mono-caption">{m.sizeLabel}</span>
                  </div>

                  <p className="model-card-desc">{m.description}</p>

                  {isDownloading && downloadProgress && (
                    <div className="model-download-progress">
                      <div
                        className={`hairline-progress ${
                          downloadProgress.percent === null ? "is-indeterminate" : ""
                        }`}
                      >
                        <div
                          className="hairline-progress-fill"
                          style={
                            downloadProgress.percent !== null
                              ? { width: `${downloadProgress.percent}%` }
                              : undefined
                          }
                        />
                      </div>
                      <span className="mono-caption">
                        {formatMb(downloadProgress.downloadedBytes)}
                        {downloadProgress.totalBytes
                          ? ` / ${formatMb(downloadProgress.totalBytes)}`
                          : ""}
                      </span>
                    </div>
                  )}

                  <div className="model-card-footer" onClick={(e) => e.stopPropagation()}>
                    <div className="model-card-tags">
                      <span className="accent-tag tag-muted">
                        {m.role === "codeSwitch"
                          ? "Bangla + English"
                          : m.role === "banglaOnly"
                            ? "Bangla Only"
                            : "English Only"}
                      </span>
                      {m.engine === "gemma4Audio" && (
                        <span className="accent-tag tag-lilac">Speech-LLM</span>
                      )}
                      {m.engine === "dualPassWhisperLlama" && (
                        <span className="accent-tag tag-lilac">Dual-Pass + LLM</span>
                      )}
                      {!m.supportsTimestamps && (
                        <span className="accent-tag tag-muted">Dictation Only</span>
                      )}
                      {m.recommended && <span className="accent-tag tag-lilac">Recommended</span>}
                      {m.installed && <span className="accent-tag tag-sun">Installed</span>}
                    </div>

                    {m.installed ? (
                      <button
                        type="button"
                        className="tactile-chip chip-sm"
                        onClick={() => triggerDelete(m.id)}
                        disabled={Boolean(downloadProgress)}
                      >
                        Delete
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="tactile-chip chip-sm is-active"
                        onClick={() => triggerDownload(m.id)}
                        disabled={Boolean(downloadProgress)}
                      >
                        {isDownloading ? "Downloading…" : "Download"}
                      </button>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </section>
  );
}
