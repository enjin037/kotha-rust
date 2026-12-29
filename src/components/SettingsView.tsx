import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import pkg from "../../package.json";
import type {
  AppSettings,
  CustomLocalImportRequest,
  CustomUrlImportRequest,
  DiarizationDownloadPayload,
  DiarizationStatus,
  GpuBackend,
  ModelCatalogEntry,
  ModelDownloadProgress,
  ModelRole,
  OutputStyle,
  TranscriptionMode,
  UpdateCheckResult,
  UpdateDownloadProgress,
  WorkerStatusInfo,
} from "../types";
import { BODY_FONT_PRESETS, STAGE_QUOTES } from "../utils";
import { FolderOpenIcon } from "./Icons";
import { InfoBar } from "./InfoBar";
import { ShortcutRecorder } from "./ShortcutRecorder";

const ENGINE_OPTIONS: Array<{ value: TranscriptionMode; label: string; hint: string }> = [
  { value: "auto", label: "auto", hint: "gemini live → unary → local gpu" },
  { value: "cloud", label: "cloud", hint: "gemini-transcribe-live-1 · 0 mb vram" },
  { value: "local", label: "local gpu", hint: "offline whisper-rs · vulkan / cuda" },
];

const GPU_BACKEND_OPTIONS: Array<{ value: GpuBackend; label: string; hint: string }> = [
  { value: "vulkan", label: "vulkan", hint: "vulkan gpu backend (amd / intel / nvidia)" },
  { value: "cuda", label: "cuda (nvidia)", hint: "nvidia cuda backend" },
];

const OUTPUT_STYLE_OPTIONS: Array<{ value: OutputStyle; label: string; hint: string }> = [
  {
    value: "mixedScript",
    label: "mixed script",
    hint: "বাংলা words in bangla script with english words in latin script",
  },
  {
    value: "cleanBangla",
    label: "clean bangla",
    hint: "pure native বাংলা script output",
  },
  {
    value: "romanized",
    label: "romanized",
    hint: "phonetic latin-script bengali alongside english words",
  },
];

const BD_VOCAB_PACKS: Array<{ id: string; label: string; count: number; hint: string }> = [
  {
    id: "tech_dev",
    label: "tech / dev",
    count: 20,
    hint: "react, typescript, tauri, rust, github, docker, কোড, সার্ভার",
  },
  {
    id: "freelancing_upwork",
    label: "freelancing / upwork",
    count: 16,
    hint: "upwork, fiverr, payoneer, bkash, nagad, milestone, ক্লায়েন্ট, পেমেন্ট",
  },
  {
    id: "dhaka_uni_slang",
    label: "dhaka uni slang",
    count: 16,
    hint: "ভাই, বস, মামা, প্যারা, জোস, আড্ডা, টিএসসি, ঢাবি, বুয়েট",
  },
  {
    id: "bd_proper_nouns",
    label: "bd proper nouns",
    count: 20,
    hint: "ঢাকা, চট্টগ্রাম, গুলশান, ধানমন্ডি, বিকাশ, নগদ, গ্রামীণফোন, পাঠাও",
  },
];

const TRIGGER_MODE_OPTIONS: Array<{ value: "toggle" | "holdToTalk"; label: string; hint: string }> = [
  { value: "toggle", label: "toggle", hint: "press once to start listening, press again to stop & paste" },
  { value: "holdToTalk", label: "hold to talk", hint: "hold your dictation key to speak, release to stop & paste" },
];

interface SettingsViewProps {
  settings: AppSettings;
  hasApiKey: boolean;
  models: ModelCatalogEntry[];
  downloadProgress: ModelDownloadProgress | null;
  workerStatus: WorkerStatusInfo;
  diarStatus: DiarizationStatus | null;
  diarDownloading: DiarizationDownloadPayload | null;
  onSaveSettings: (next: AppSettings) => Promise<void>;
  onSaveApiKey: (apiKey: string) => Promise<void>;
  onClearApiKey: () => Promise<void>;
  onDownloadModel: (modelId: string) => Promise<void>;
  onDeleteModel: (modelId: string) => Promise<void>;
  onImportCustomLocalModel: (req: CustomLocalImportRequest) => Promise<string>;
  onDownloadCustomUrlModel: (req: CustomUrlImportRequest) => Promise<string>;
  onUnloadWorker: () => Promise<void>;
  onDownloadDiarization: () => Promise<void>;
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
  diarStatus,
  diarDownloading,
  onSaveSettings,
  onSaveApiKey,
  onClearApiKey,
  onDownloadModel,
  onDeleteModel,
  onImportCustomLocalModel,
  onDownloadCustomUrlModel,
  onUnloadWorker,
  onDownloadDiarization,
}: SettingsViewProps) {
  const [editingKey, setEditingKey] = useState<boolean>(false);
  const [editingVocab, setEditingVocab] = useState<boolean>(false);
  const [checkingUpdate, setCheckingUpdate] = useState<boolean>(false);
  const [updateResult, setUpdateResult] = useState<UpdateCheckResult | null>(null);
  const [updateDownloading, setUpdateDownloading] = useState<UpdateDownloadProgress | null>(null);
  const [inputDevices, setInputDevices] = useState<string[]>([]);
  const [customFontInput, setCustomFontInput] = useState<string>(settings.customBodyFont ?? "");
  const [addingCustomModel, setAddingCustomModel] = useState<boolean>(false);
  const [customModelMode, setCustomModelMode] = useState<"local" | "url">("local");
  const [customName, setCustomName] = useState<string>("");
  const [customRole, setCustomRole] = useState<ModelRole>("codeSwitch");
  const [customTimestamps, setCustomTimestamps] = useState<boolean>(true);
  const [customFilePath, setCustomFilePath] = useState<string>("");
  const [customMmprojPath, setCustomMmprojPath] = useState<string>("");
  const [customUrl, setCustomUrl] = useState<string>("");
  const [customMmprojUrl, setCustomMmprojUrl] = useState<string>("");
  const [customBusy, setCustomBusy] = useState<boolean>(false);

  useEffect(() => {
    setCustomFontInput(settings.customBodyFont ?? "");
  }, [settings.customBodyFont]);

  useEffect(() => {
    invoke<string[]>("list_input_devices")
      .then((devices) => setInputDevices(devices))
      .catch(() => {});
  }, []);

  useEffect(() => {
    if (hasApiKey) {
      setEditingKey(false);
    }
  }, [hasApiKey]);

  useEffect(() => {
    let unlisten: (() => void) | null = null;
    listen<UpdateDownloadProgress>("update-download-progress", (event) => {
      setUpdateDownloading(event.payload);
    })
      .then((fn) => {
        unlisten = fn;
      })
      .catch(() => {});
    return () => {
      if (unlisten) unlisten();
    };
  }, []);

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

  async function handleToggleVocabPack(packId: string) {
    const active = settings.activeVocabPacks.includes(packId);
    const activeVocabPacks = active
      ? settings.activeVocabPacks.filter((id) => id !== packId)
      : [...settings.activeVocabPacks, packId];
    await patchSettings({ activeVocabPacks });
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

  async function triggerDelete(model: ModelCatalogEntry) {
    setError(null);
    setFeedback(null);
    try {
      await onDeleteModel(model.id);
      if (model.isCustom && settings.localModelId === model.id) {
        await onSaveSettings({ ...settings, localModelId: "large-v3-turbo-q5_0" });
      }
      if (model.customSource === "localPath") {
        setFeedback(`removed '${model.name}' from kotha (your local file was not deleted).`);
      } else {
        setFeedback(`removed local model '${model.name}'.`);
      }
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  function handleCustomRoleChange(nextRole: ModelRole) {
    setCustomRole(nextRole);
    setCustomTimestamps(nextRole !== "banglaOnly");
  }

  async function handlePickCustomModelFile(isMmproj: boolean) {
    setError(null);
    try {
      const picked = await open({
        multiple: false,
        title: isMmproj ? "select mmproj.gguf audio projector" : "select .bin (ggml) or .gguf model",
        filters: isMmproj
          ? [{ name: "GGUF Projector", extensions: ["gguf"] }]
          : [{ name: "Whisper GGML / GGUF", extensions: ["bin", "gguf"] }],
      });
      if (typeof picked === "string" && picked.trim()) {
        if (isMmproj) {
          setCustomMmprojPath(picked.trim());
        } else {
          setCustomFilePath(picked.trim());
          if (!customName.trim()) {
            const base = picked.trim().split(/[\\/]/).pop() ?? "";
            setCustomName(base.replace(/\.(bin|gguf)$/i, ""));
          }
        }
      }
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function handleSubmitCustomModel(event: React.FormEvent) {
    event.preventDefault();
    setError(null);
    setFeedback(null);
    setCustomBusy(true);
    try {
      let modelId: string;
      if (customModelMode === "local") {
        modelId = await onImportCustomLocalModel({
          name: customName.trim(),
          filePath: customFilePath.trim(),
          mmprojPath: customMmprojPath.trim() ? customMmprojPath.trim() : null,
          role: customRole,
          supportsTimestamps: customTimestamps,
        });
      } else {
        modelId = await onDownloadCustomUrlModel({
          name: customName.trim(),
          url: customUrl.trim(),
          mmprojUrl: customMmprojUrl.trim() ? customMmprojUrl.trim() : null,
          role: customRole,
          supportsTimestamps: customTimestamps,
        });
      }
      await onSaveSettings({ ...settings, localModelId: modelId });
      setFeedback(`custom model '${customName.trim().toLowerCase()}' added and selected.`);
      setAddingCustomModel(false);
      setCustomName("");
      setCustomFilePath("");
      setCustomMmprojPath("");
      setCustomUrl("");
      setCustomMmprojUrl("");
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setCustomBusy(false);
    }
  }

  async function handleChooseMeetingFolder() {
    setError(null);
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "select transcript output folder",
      });
      if (typeof picked === "string" && picked.trim()) {
        await patchSettings({ meetingOutputDir: picked.trim() }, "meeting output folder updated.");
      }
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function handleDownloadDiarizationPack() {
    setError(null);
    setFeedback(null);
    try {
      await onDownloadDiarization();
      setFeedback("speaker diarization onnx pack installed.");
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function handleCheckForUpdates() {
    setCheckingUpdate(true);
    setError(null);
    setFeedback(null);
    try {
      const res = await invoke<UpdateCheckResult>("check_for_updates");
      setUpdateResult(res);
      if (!res.updateAvailable) {
        setFeedback(`kotha v${res.currentVersion.toLowerCase()} is up to date.`);
      }
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setCheckingUpdate(false);
    }
  }

  async function handleRefreshInputDevices() {
    try {
      const devices = await invoke<string[]>("list_input_devices");
      setInputDevices(devices);
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function handleSaveCustomFont(event: React.FormEvent) {
    event.preventDefault();
    const trimmed = customFontInput.trim();
    await patchSettings(
      { customBodyFont: trimmed ? trimmed : null },
      trimmed ? `custom body font set to '${trimmed.toLowerCase()}'.` : "custom body font cleared.",
    );
  }

  async function handleDownloadAndInstallUpdate() {
    if (!updateResult?.downloadUrl || !updateResult.assetName) return;
    setError(null);
    setFeedback(null);
    setUpdateDownloading({
      filename: updateResult.assetName,
      downloadedBytes: 0,
      totalBytes: updateResult.assetSizeBytes,
      percent: 0,
    });
    try {
      await invoke<string>("download_and_launch_update", {
        downloadUrl: updateResult.downloadUrl,
        filename: updateResult.assetName,
      });
      setFeedback("installer launched — follow the windows setup prompt to finish updating.");
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setUpdateDownloading(null);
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

        {/* Row 0b: Output Style */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">output style</div>
              <div className="editorial-row-desc">
                choose script formatting for live dictation — synced live with the system tray menu.
              </div>
            </div>
            <div className="editorial-row-actions" role="radiogroup" aria-label="output style">
              {OUTPUT_STYLE_OPTIONS.map((opt) => {
                const isActive = settings.outputStyle === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="radio"
                    aria-checked={isActive}
                    className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                    onClick={() => patchSettings({ outputStyle: opt.value })}
                    disabled={saving}
                    title={opt.hint}
                  >
                    {opt.label}
                  </button>
                );
              })}
            </div>
          </div>
        </div>

        {/* Row 0c: Context & Power */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">context &amp; power</div>
              <div className="editorial-row-desc">
                cursor mode adapts tone for chat, documents, and filler-stripped email; battery
                saver favors cloud or lighter local models when unplugged.
              </div>
            </div>
            <div className="editorial-row-actions">
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.cursorModeEnabled ? "is-active" : ""}`}
                onClick={() =>
                  patchSettings({ cursorModeEnabled: !settings.cursorModeEnabled })
                }
                disabled={saving}
                title="detects active windows app at dictation start to tailor chat, document, or email output"
              >
                cursor mode · {settings.cursorModeEnabled ? "on" : "off"}
              </button>
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.batterySaver ? "is-active" : ""}`}
                onClick={() => patchSettings({ batterySaver: !settings.batterySaver })}
                disabled={saving}
                title="on laptop battery, prefers cloud or lighter local whisper profiles without changing saved settings"
              >
                battery saver · {settings.batterySaver ? "on" : "off"}
              </button>
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.englishSpellFix ? "is-active" : ""}`}
                onClick={() => patchSettings({ englishSpellFix: !settings.englishSpellFix })}
                disabled={saving}
                title="latin-only spell corrector for local whisper dictation (never modifies বাংলা words)"
              >
                english spell fix · {settings.englishSpellFix ? "on" : "off"}
              </button>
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

        {/* Row 2: Instant Behavior Chips & Dynamic Dictation Shortcut */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">delivery, trigger &amp; shortcut</div>
              <div className="editorial-row-desc">
                modifier-safe ctrl+v delivery (never clobbers images/files), press esc while
                listening to cancel cleanly.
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
            </div>
          </div>

          <div className="editorial-subrow">
            <span className="mono-caption">dictation shortcut</span>
            <ShortcutRecorder
              value={settings.hotkey}
              defaultValue="Ctrl+Alt+Space"
              ariaLabel="record dictation shortcut"
              disabled={saving}
              onCommit={async (nextShortcut) => {
                await onSaveSettings({ ...settings, hotkey: nextShortcut });
                setFeedback(`dictation shortcut set to ${nextShortcut.toLowerCase()}.`);
              }}
            />
          </div>

          <div className="editorial-subrow">
            <span className="mono-caption">trigger mode</span>
            <div className="editorial-row-actions" role="radiogroup" aria-label="trigger mode">
              {TRIGGER_MODE_OPTIONS.map((opt) => {
                const isActive = settings.triggerMode === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    role="radio"
                    aria-checked={isActive}
                    className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                    onClick={() => patchSettings({ triggerMode: opt.value })}
                    disabled={saving}
                    title={opt.hint}
                  >
                    {opt.label}
                  </button>
                );
              })}
              <span className="chip-divider" aria-hidden="true" />
              <button
                type="button"
                className={`tactile-chip chip-sm ${
                  settings.autoStopOnPause && settings.triggerMode === "toggle" ? "is-active" : ""
                }`}
                onClick={() =>
                  patchSettings({ autoStopOnPause: !settings.autoStopOnPause })
                }
                disabled={saving || settings.triggerMode === "holdToTalk"}
                title={
                  settings.triggerMode === "holdToTalk"
                    ? "suppressed while hold to talk is active"
                    : "automatically stop & paste after 3 seconds of silence following speech"
                }
              >
                auto-stop on pause (3s) · {settings.autoStopOnPause ? "on" : "off"}
              </button>
            </div>
          </div>
        </div>

        {/* Row 2.5: System-Wide Phonetic Keyboard */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">phonetic keyboard</div>
              <div className="editorial-row-desc">
                avro / ridmik · converts on space · backtick <code>`Word</code> keeps english ·{" "}
                <code>shift+backspace</code> reverts · try pechalo →{" "}
                <span lang="bn">প্যাঁচালো</span>
              </div>
            </div>
            <div className="editorial-row-actions">
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.phoneticKeyboardEnabled ? "is-active" : ""}`}
                onClick={() =>
                  patchSettings({
                    phoneticKeyboardEnabled: !settings.phoneticKeyboardEnabled,
                  })
                }
                disabled={saving}
              >
                phonetic keyboard · {settings.phoneticKeyboardEnabled ? "on" : "off"}
              </button>
            </div>
          </div>

          <div className="editorial-subrow">
            <span className="mono-caption">toggle shortcut</span>
            <ShortcutRecorder
              value={settings.phoneticHotkey}
              defaultValue="Ctrl+Alt+B"
              ariaLabel="record phonetic keyboard shortcut"
              disabled={saving}
              onCommit={async (nextShortcut) => {
                await onSaveSettings({ ...settings, phoneticHotkey: nextShortcut });
                setFeedback(`phonetic shortcut set to ${nextShortcut.toLowerCase()}.`);
              }}
            />
          </div>

          <div className="editorial-subrow">
            <span className="mono-caption">smart typing guards</span>
            <div className="editorial-row-actions">
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.phoneticPauseInCode ? "is-active" : ""}`}
                onClick={() =>
                  patchSettings({ phoneticPauseInCode: !settings.phoneticPauseInCode })
                }
                disabled={saving}
                title="auto-pause phonetic conversion in vs code, cursor, terminals, and ides"
              >
                pause in ides / terminals · {settings.phoneticPauseInCode ? "on" : "off"}
              </button>
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.phoneticBanglaDigits ? "is-active" : ""}`}
                onClick={() =>
                  patchSettings({ phoneticBanglaDigits: !settings.phoneticBanglaDigits })
                }
                disabled={saving}
                title="convert 0-9 to ০-৯ (decimals like 3.14 always stay ascii)"
              >
                bangla digits · {settings.phoneticBanglaDigits ? "on" : "off"}
              </button>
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

          <div className="editorial-subrow">
            <div className="editorial-subrow-copy">
              <span className="mono-caption">
                bd vocabulary packs · merged at runtime without editing your personal list
              </span>
            </div>
            <div className="editorial-row-actions">
              {BD_VOCAB_PACKS.map((pack) => {
                const isActive = settings.activeVocabPacks.includes(pack.id);
                return (
                  <button
                    key={pack.id}
                    type="button"
                    aria-pressed={isActive}
                    className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                    onClick={() => handleToggleVocabPack(pack.id)}
                    disabled={saving}
                    title={pack.hint}
                  >
                    <span>{pack.label}</span>
                    <span className="mono-caption">· {pack.count}</span>
                  </button>
                );
              })}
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
              <button
                type="button"
                className={`tactile-chip chip-sm ${addingCustomModel ? "is-active" : ""}`}
                onClick={() => setAddingCustomModel((v) => !v)}
                disabled={Boolean(downloadProgress) || customBusy}
              >
                {addingCustomModel ? "close" : "+ add custom model"}
              </button>
            </div>
          </div>

          {addingCustomModel && (
            <form className="inline-disclosure-col wash-card" onSubmit={handleSubmitCustomModel}>
              <div className="editorial-subrow">
                <div className="editorial-row-actions" role="radiogroup" aria-label="custom model source">
                  <button
                    type="button"
                    role="radio"
                    aria-checked={customModelMode === "local"}
                    className={`tactile-chip chip-sm ${customModelMode === "local" ? "is-active" : ""}`}
                    onClick={() => setCustomModelMode("local")}
                    disabled={customBusy}
                  >
                    import local file
                  </button>
                  <button
                    type="button"
                    role="radio"
                    aria-checked={customModelMode === "url"}
                    className={`tactile-chip chip-sm ${customModelMode === "url" ? "is-active" : ""}`}
                    onClick={() => setCustomModelMode("url")}
                    disabled={customBusy}
                  >
                    download from url
                  </button>
                </div>
                <span className="mono-caption">
                  {customModelMode === "local"
                    ? "in-place path · zero disk copy"
                    : "auto-converts hf /blob/ → /resolve/"}
                </span>
              </div>

              <input
                type="text"
                className="editorial-input"
                value={customName}
                onChange={(e) => setCustomName(e.target.value)}
                placeholder="display name (e.g. whisper medium bn-en-cs)…"
                required
                disabled={customBusy}
              />

              {customModelMode === "local" ? (
                <>
                  <div className="inline-disclosure">
                    <input
                      type="text"
                      className="editorial-input"
                      value={customFilePath}
                      onChange={(e) => setCustomFilePath(e.target.value)}
                      placeholder="path to .bin (whisper ggml) or .gguf model…"
                      required
                      disabled={customBusy}
                    />
                    <button
                      type="button"
                      className="tactile-chip chip-sm"
                      onClick={() => handlePickCustomModelFile(false)}
                      disabled={customBusy}
                    >
                      browse
                    </button>
                  </div>
                  {customFilePath.toLowerCase().endsWith(".gguf") && (
                    <div className="inline-disclosure">
                      <input
                        type="text"
                        className="editorial-input"
                        value={customMmprojPath}
                        onChange={(e) => setCustomMmprojPath(e.target.value)}
                        placeholder="path to mmproj.gguf audio projector…"
                        disabled={customBusy}
                      />
                      <button
                        type="button"
                        className="tactile-chip chip-sm"
                        onClick={() => handlePickCustomModelFile(true)}
                        disabled={customBusy}
                      >
                        browse mmproj
                      </button>
                    </div>
                  )}
                </>
              ) : (
                <>
                  <input
                    type="url"
                    className="editorial-input"
                    value={customUrl}
                    onChange={(e) => setCustomUrl(e.target.value)}
                    placeholder="https://huggingface.co/.../model.bin or .gguf"
                    required
                    disabled={customBusy}
                  />
                  {customUrl.toLowerCase().includes(".gguf") && (
                    <input
                      type="url"
                      className="editorial-input"
                      value={customMmprojUrl}
                      onChange={(e) => setCustomMmprojUrl(e.target.value)}
                      placeholder="https://huggingface.co/.../mmproj.gguf (required for gguf)"
                      disabled={customBusy}
                    />
                  )}
                </>
              )}

              <div className="editorial-subrow">
                <div className="editorial-row-actions" role="radiogroup" aria-label="custom model role">
                  {(
                    [
                      { id: "codeSwitch", label: "bangla + english" },
                      { id: "banglaOnly", label: "bangla only" },
                      { id: "englishOnly", label: "english only" },
                    ] as Array<{ id: ModelRole; label: string }>
                  ).map((roleOpt) => (
                    <button
                      key={roleOpt.id}
                      type="button"
                      role="radio"
                      aria-checked={customRole === roleOpt.id}
                      className={`tactile-chip chip-sm ${customRole === roleOpt.id ? "is-active" : ""}`}
                      onClick={() => handleCustomRoleChange(roleOpt.id)}
                      disabled={customBusy}
                    >
                      {roleOpt.label}
                    </button>
                  ))}
                  <span className="chip-divider" aria-hidden="true" />
                  <button
                    type="button"
                    className={`tactile-chip chip-sm ${customTimestamps ? "is-active" : ""}`}
                    onClick={() => setCustomTimestamps((v) => !v)}
                    disabled={customBusy}
                    title="enable if this model supports segment timestamps for meeting sessions"
                  >
                    timestamps · {customTimestamps ? "on" : "off"}
                  </button>
                </div>

                <button
                  type="submit"
                  className="cta-pill cta-pill-primary cta-pill-sm"
                  disabled={customBusy}
                >
                  {customBusy
                    ? customModelMode === "url"
                      ? "downloading…"
                      : "validating…"
                    : customModelMode === "url"
                      ? "download & validate"
                      : "import model"}
                </button>
              </div>

              {customBusy && downloadProgress && (
                <div
                  className={`hairline-progress ${
                    downloadProgress.percent === null ? "is-indeterminate" : ""
                  }`}
                >
                  <div
                    className="hairline-progress-fill"
                    style={
                      downloadProgress.percent !== null
                        ? { transform: `scaleX(${downloadProgress.percent / 100})` }
                        : undefined
                    }
                  />
                </div>
              )}
            </form>
          )}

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
                      {!m.supportsTimestamps && (
                        <span className="accent-tag tag-muted">dictation only</span>
                      )}
                      {m.isCustom && (
                        <span className="accent-tag tag-muted">
                          {m.customSource === "localPath" ? "custom · local" : "custom · url"}
                        </span>
                      )}
                      {m.recommended && <span className="accent-tag tag-lilac">recommended</span>}
                      {m.installed && <span className="accent-tag tag-sun">installed</span>}
                    </div>

                    {m.isCustom ? (
                      <button
                        type="button"
                        className="tactile-chip chip-sm"
                        onClick={() => triggerDelete(m)}
                        disabled={Boolean(downloadProgress)}
                        title={
                          m.customSource === "localPath"
                            ? "removes from kotha without deleting your file on disk"
                            : "removes from kotha and deletes the downloaded file"
                        }
                      >
                        {m.customSource === "localPath" ? "remove" : "delete"}
                      </button>
                    ) : m.installed ? (
                      <button
                        type="button"
                        className="tactile-chip chip-sm"
                        onClick={() => triggerDelete(m)}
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

        {/* Row 5: Meeting Sessions Defaults */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">meeting sessions</div>
              <div className="editorial-row-desc">
                default pipeline, speaker diarization pack, and markdown transcript output folder.
              </div>
            </div>
            <div className="editorial-row-actions">
              <button
                type="button"
                className={`tactile-chip chip-sm ${!settings.meetingCloud ? "is-active" : ""}`}
                onClick={() => patchSettings({ meetingCloud: false })}
                disabled={saving}
              >
                local vulkan
              </button>
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.meetingCloud ? "is-active" : ""}`}
                onClick={() => patchSettings({ meetingCloud: true })}
                disabled={saving}
                title="uploads via gemini files api and deletes immediately after completion or error"
              >
                cloud · auto-delete
              </button>
              <span className="chip-divider" aria-hidden="true" />
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.meetingDiarize ? "is-active" : ""}`}
                onClick={() => patchSettings({ meetingDiarize: !settings.meetingDiarize })}
                disabled={saving}
              >
                speakers · {settings.meetingDiarize ? "on" : "off"}
              </button>
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.meetingPolish ? "is-active" : ""}`}
                onClick={() => patchSettings({ meetingPolish: !settings.meetingPolish })}
                disabled={saving || (!hasApiKey && !settings.meetingPolish)}
                title={
                  hasApiKey
                    ? "writes a cleaned .polished.md via gemini-helium"
                    : "add a gemini api key above to enable markdown polish"
                }
              >
                gemini polish · {settings.meetingPolish ? "on" : "off"}
              </button>
            </div>
          </div>

          <div className="editorial-subrow">
            <div className="editorial-subrow-copy">
              <span className="mono-caption editorial-path-truncate" title={settings.meetingOutputDir ?? "beside audio file"}>
                output folder: {settings.meetingOutputDir ?? "beside audio file"}
              </span>
            </div>
            <div className="editorial-row-actions">
              {diarStatus && (
                diarStatus.installed ? (
                  <span className="accent-tag tag-sun">onnx pack installed</span>
                ) : (
                  <button
                    type="button"
                    className="tactile-chip chip-sm chip-lilac"
                    onClick={handleDownloadDiarizationPack}
                    disabled={Boolean(diarDownloading)}
                  >
                    {diarDownloading
                      ? `${diarDownloading.label.toLowerCase()} (${diarDownloading.percent}%)`
                      : `download onnx pack · ${diarStatus.sizeLabel.toLowerCase()}`}
                  </button>
                )
              )}
              <button
                type="button"
                className="tactile-chip chip-sm"
                onClick={handleChooseMeetingFolder}
                disabled={saving}
              >
                <FolderOpenIcon size={13} />
                <span>choose folder</span>
              </button>
              {settings.meetingOutputDir && (
                <button
                  type="button"
                  className="tactile-chip chip-sm"
                  onClick={() => patchSettings({ meetingOutputDir: null }, "meeting output folder reset.")}
                  disabled={saving}
                >
                  reset
                </button>
              )}
            </div>
          </div>

          {diarDownloading && (
            <div className="hairline-progress">
              <div
                className="hairline-progress-fill"
                style={{ transform: `scaleX(${diarDownloading.percent / 100})` }}
              />
            </div>
          )}
        </div>

        {/* Row 5.5: Appearance & System (Body Font Picker, Microphone Picker, Launch on Login) */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">appearance &amp; system</div>
              <div className="editorial-row-desc">
                body font preset (logos, hero quotes &amp; dock stay locked), microphone device, and
                windows login startup.
              </div>
            </div>
            <div className="editorial-row-actions">
              <button
                type="button"
                className={`tactile-chip chip-sm ${settings.launchOnLogin ? "is-active" : ""}`}
                onClick={() =>
                  patchSettings(
                    { launchOnLogin: !settings.launchOnLogin },
                    !settings.launchOnLogin
                      ? "kotha will launch minimized to the tray on windows login."
                      : "removed kotha from windows login startup.",
                  )
                }
                disabled={saving}
              >
                launch on login · {settings.launchOnLogin ? "on" : "off"}
              </button>
            </div>
          </div>

          <div className="editorial-subrow">
            <span className="mono-caption">body font</span>
            <div className="editorial-row-actions" role="radiogroup" aria-label="body font preset">
              {BODY_FONT_PRESETS.map((preset) => {
                const isActive = settings.bodyFontPreset === preset.id;
                return (
                  <button
                    key={preset.id}
                    type="button"
                    role="radio"
                    aria-checked={isActive}
                    className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                    onClick={() => patchSettings({ bodyFontPreset: preset.id })}
                    disabled={saving}
                  >
                    {preset.label}
                  </button>
                );
              })}
            </div>
          </div>

          <form className="inline-disclosure" onSubmit={handleSaveCustomFont}>
            <input
              type="text"
              className="editorial-input"
              value={customFontInput}
              onChange={(e) => setCustomFontInput(e.target.value)}
              placeholder="optional installed windows font (e.g. inter, segoe ui)…"
              aria-label="custom windows body font"
            />
            <button
              type="submit"
              className="tactile-chip chip-sm"
              disabled={saving}
            >
              apply font
            </button>
            {settings.customBodyFont && (
              <button
                type="button"
                className="tactile-chip chip-sm"
                onClick={() => {
                  setCustomFontInput("");
                  patchSettings({ customBodyFont: null }, "custom body font cleared.");
                }}
                disabled={saving}
              >
                clear
              </button>
            )}
          </form>

          <div className="editorial-subrow">
            <span className="mono-caption">microphone</span>
            <div className="editorial-row-actions">
              <select
                className="editorial-select"
                aria-label="microphone input device"
                value={settings.inputDeviceName ?? ""}
                onChange={(e) =>
                  patchSettings({
                    inputDeviceName: e.target.value ? e.target.value : null,
                  })
                }
                disabled={saving}
              >
                <option value="">system default microphone</option>
                {settings.inputDeviceName &&
                  !inputDevices.includes(settings.inputDeviceName) && (
                    <option value={settings.inputDeviceName}>
                      {settings.inputDeviceName} (unplugged · falls back to default)
                    </option>
                  )}
                {inputDevices.map((name) => (
                  <option key={name} value={name}>
                    {name}
                  </option>
                ))}
              </select>
              <button
                type="button"
                className="tactile-chip chip-sm"
                onClick={handleRefreshInputDevices}
                disabled={saving}
              >
                refresh
              </button>
            </div>
          </div>
        </div>

        {/* Row 6: GitHub Releases Updates */}
        <div className="editorial-row">
          <div className="editorial-row-main">
            <div>
              <div className="editorial-row-title">updates</div>
              <div className="editorial-row-desc">
                check github releases for newer windows installers — 1-click download and launch.
              </div>
            </div>
            <div className="editorial-row-actions">
              <span className="mono-chip mono-chip-sm">v{pkg.version.toLowerCase()}</span>
              {updateResult && (
                <span
                  className={`accent-tag ${updateResult.updateAvailable ? "tag-lilac" : "tag-muted"}`}
                >
                  {updateResult.updateAvailable
                    ? `v${updateResult.latestVersion.toLowerCase()} available`
                    : "up to date"}
                </span>
              )}
              <button
                type="button"
                className="tactile-chip chip-sm"
                onClick={handleCheckForUpdates}
                disabled={checkingUpdate || Boolean(updateDownloading)}
              >
                {checkingUpdate ? "checking…" : "check for updates"}
              </button>
              {updateResult?.updateAvailable &&
                updateResult.downloadUrl &&
                updateResult.assetName && (
                  <button
                    type="button"
                    className="cta-pill cta-pill-primary cta-pill-sm"
                    onClick={handleDownloadAndInstallUpdate}
                    disabled={Boolean(updateDownloading)}
                  >
                    {updateDownloading ? "downloading…" : "download & install"}
                  </button>
                )}
            </div>
          </div>

          {updateDownloading && (
            <div className="inline-disclosure-col">
              <div className="editorial-subrow">
                <span className="mono-caption">{updateDownloading.filename.toLowerCase()}</span>
                <span className="mono-caption">
                  {formatMb(updateDownloading.downloadedBytes)}
                  {updateDownloading.totalBytes
                    ? ` / ${formatMb(updateDownloading.totalBytes)}`
                    : ""}
                  {updateDownloading.percent !== null ? ` (${updateDownloading.percent}%)` : ""}
                </span>
              </div>
              <div
                className={`hairline-progress ${
                  updateDownloading.percent === null ? "is-indeterminate" : ""
                }`}
              >
                <div
                  className="hairline-progress-fill"
                  style={
                    updateDownloading.percent !== null
                      ? { transform: `scaleX(${updateDownloading.percent / 100})` }
                      : undefined
                  }
                />
              </div>
            </div>
          )}
        </div>
      </div>
    </section>
  );
}
