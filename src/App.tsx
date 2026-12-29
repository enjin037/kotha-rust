import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import pkg from "../package.json";
import { DictationView } from "./components/DictationView";
import { DismissIcon, MaximizeIcon, MinimizeIcon, MoonIcon, SunIcon } from "./components/Icons";
import { InfoBar } from "./components/InfoBar";
import { MeetingsView } from "./components/MeetingsView";
import { SettingsView } from "./components/SettingsView";
import {
  applyBodyFont,
  getResolvedTheme,
  persistThemeOverride,
  subscribeSystemAndStorageTheme,
  type ThemeChoice,
} from "./theme";
import type {
  AppSettings,
  CustomLocalImportRequest,
  CustomUrlImportRequest,
  DiarizationDownloadPayload,
  DiarizationStatus,
  DictationCompletedPayload,
  DictationErrorPayload,
  DictationEventPayload,
  DictationStatus,
  EngineKind,
  ModelCatalogEntry,
  ModelDownloadProgress,
  WorkerStatusInfo,
} from "./types";
import { DEFAULT_LOCAL_MODEL_ID, formatHotkeyLabel, resolveActiveEngineBadge } from "./utils";

type StageId = "dictation" | "meetings" | "settings";

const STAGE_ORDER: StageId[] = ["dictation", "meetings", "settings"];

const STAGE_LABELS: Record<StageId, string> = {
  dictation: "dictate",
  meetings: "meetings",
  settings: "settings",
};

const DEFAULT_SETTINGS: AppSettings = {
  mode: "auto",
  customVocabulary: [],
  hotkey: "Ctrl+Alt+Space",
  triggerMode: "toggle",
  autoStopOnPause: false,
  autoPaste: true,
  restoreClipboard: true,
  localModelId: DEFAULT_LOCAL_MODEL_ID,
  gpuBackend: "vulkan",
  workerIdleUnloadSecs: 300,
  outputStyle: "mixedScript",
  cursorModeEnabled: false,
  activeVocabPacks: [],
  batterySaver: false,
  englishSpellFix: true,
  phoneticKeyboardEnabled: false,
  phoneticHotkey: "Ctrl+Alt+B",
  phoneticPauseInCode: true,
  phoneticBanglaDigits: true,
  bodyFontPreset: "jakarta-siliguri",
  customBodyFont: null,
  inputDeviceName: null,
  launchOnLogin: false,
  meetingCloud: false,
  meetingDiarize: true,
  meetingPolish: false,
  meetingOutputDir: null,
};

export default function App() {
  const [activeStage, setActiveStage] = useState<StageId>("dictation");
  const [theme, setTheme] = useState<ThemeChoice>(getResolvedTheme);
  const [status, setStatus] = useState<DictationStatus>("idle");
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [hasApiKey, setHasApiKey] = useState<boolean>(false);
  const [models, setModels] = useState<ModelCatalogEntry[]>([]);
  const [downloadProgress, setDownloadProgress] = useState<ModelDownloadProgress | null>(null);
  const [diarStatus, setDiarStatus] = useState<DiarizationStatus | null>(null);
  const [diarDownloading, setDiarDownloading] = useState<DiarizationDownloadPayload | null>(null);
  const [workerStatus, setWorkerStatus] = useState<WorkerStatusInfo>({
    running: false,
    device: null,
    modelPath: null,
  });
  const [lastResult, setLastResult] = useState<DictationCompletedPayload | null>(null);
  const [lastEngineKind, setLastEngineKind] = useState<EngineKind | null>(null);
  const [completedSeq, setCompletedSeq] = useState<number>(0);
  const [engineFallbackFlashing, setEngineFallbackFlashing] = useState<boolean>(false);
  const [dictationError, setDictationError] = useState<string | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);
  const fallbackTimerRef = useRef<number | null>(null);

  useEffect(() => subscribeSystemAndStorageTheme(setTheme), []);

  useEffect(() => {
    applyBodyFont(settings.bodyFontPreset, settings.customBodyFont);
  }, [settings.bodyFontPreset, settings.customBodyFont]);

  useEffect(() => {
    const unlisteners: Array<() => void> = [];

    async function hydrate() {
      try {
        const [initialStatus, loadedSettings, keyPresent, catalog, worker, diar] =
          await Promise.all([
            invoke<DictationStatus>("get_dictation_state"),
            invoke<AppSettings>("get_settings"),
            invoke<boolean>("has_api_key"),
            invoke<ModelCatalogEntry[]>("list_models"),
            invoke<WorkerStatusInfo>("get_worker_status"),
            invoke<DiarizationStatus>("get_diarization_status").catch(() => null),
          ]);

        setStatus(initialStatus);
        setSettings(loadedSettings);
        setHasApiKey(keyPresent);
        setModels(catalog);
        setWorkerStatus(worker);
        if (diar) setDiarStatus(diar);

        unlisteners.push(
          await listen<AppSettings>("settings-changed", (event) => {
            setSettings((prev) => {
              if (
                prev.mode !== event.payload.mode ||
                prev.gpuBackend !== event.payload.gpuBackend
              ) {
                setLastEngineKind(null);
              }
              return event.payload;
            });
          }),
          await listen<DictationEventPayload>("dictation-state-changed", (event) => {
            setStatus(event.payload.status);
            if (event.payload.status === "listening") {
              setDictationError(null);
            }
          }),
          await listen<DictationCompletedPayload>("dictation-completed", async (event) => {
            setLastResult(event.payload);
            setLastEngineKind(event.payload.engineKind);
            setCompletedSeq((seq) => seq + 1);
            setDictationError(null);

            if (event.payload.fallbackUsed) {
              setEngineFallbackFlashing(false);
              window.requestAnimationFrame(() => setEngineFallbackFlashing(true));
              if (fallbackTimerRef.current !== null) {
                window.clearTimeout(fallbackTimerRef.current);
              }
              fallbackTimerRef.current = window.setTimeout(() => {
                setEngineFallbackFlashing(false);
                fallbackTimerRef.current = null;
              }, 1450);
            }

            const refreshed = await invoke<WorkerStatusInfo>("get_worker_status").catch(
              () => null,
            );
            if (refreshed) setWorkerStatus(refreshed);
          }),
          await listen<WorkerStatusInfo>("worker-status-changed", (event) => {
            setWorkerStatus(event.payload);
          }),
          await listen<DictationErrorPayload>("dictation-error", (event) => {
            setDictationError(event.payload.message.toLowerCase());
          }),
          await listen<ModelDownloadProgress>("model-download-progress", (event) => {
            setDownloadProgress(event.payload);
          }),
          await listen<DiarizationDownloadPayload>("diarization-download-progress", (event) => {
            setDiarDownloading(event.payload);
          }),
        );
      } catch (err) {
        setBootError(String(err).toLowerCase());
      }
    }

    hydrate();
    return () => {
      if (fallbackTimerRef.current !== null) {
        window.clearTimeout(fallbackTimerRef.current);
      }
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, []);

  function stageStateClass(id: StageId): string {
    const activeIdx = STAGE_ORDER.indexOf(activeStage);
    const idx = STAGE_ORDER.indexOf(id);
    if (idx === activeIdx) return "is-active";
    return idx < activeIdx ? "is-left" : "is-right";
  }

  function handleToggleTheme() {
    const next: ThemeChoice = theme === "light" ? "dark" : "light";
    setTheme(next);
    persistThemeOverride(next);
  }

  async function handleToggleDictation() {
    setDictationError(null);
    const next = await invoke<DictationStatus>("toggle_dictation");
    setStatus(next);
  }

  async function handleSaveSettings(next: AppSettings) {
    const prevBackend = settings.gpuBackend;
    const prevMode = settings.mode;
    const saved = await invoke<AppSettings>("save_settings", { newSettings: next });
    setSettings(saved);
    if (saved.mode !== prevMode || saved.gpuBackend !== prevBackend) {
      setLastEngineKind(null);
    }
    if (saved.gpuBackend !== prevBackend) {
      const [refreshedModels, refreshedWorker] = await Promise.all([
        invoke<ModelCatalogEntry[]>("list_models"),
        invoke<WorkerStatusInfo>("get_worker_status"),
      ]);
      setModels(refreshedModels);
      setWorkerStatus(refreshedWorker);
    }
  }

  async function handleSaveApiKey(apiKey: string) {
    await invoke("set_api_key", { apiKey });
    setHasApiKey(true);
    setLastEngineKind(null);
    setDictationError(null);
  }

  async function handleClearApiKey() {
    await invoke("clear_api_key");
    setHasApiKey(false);
    setLastEngineKind(null);
  }

  async function handleDownloadModel(modelId: string) {
    setDownloadProgress({ modelId, downloadedBytes: 0, totalBytes: null, percent: 0 });
    try {
      const updated = await invoke<ModelCatalogEntry[]>("download_model", { modelId });
      setModels(updated);
    } finally {
      setDownloadProgress(null);
    }
  }

  async function handleDeleteModel(modelId: string) {
    const updated = await invoke<ModelCatalogEntry[]>("delete_model", { modelId });
    setModels(updated);
  }

  async function handleImportCustomLocalModel(req: CustomLocalImportRequest): Promise<string> {
    const [modelId, updated] = await invoke<[string, ModelCatalogEntry[]]>(
      "import_custom_local_model",
      { request: req },
    );
    setModels(updated);
    return modelId;
  }

  async function handleDownloadCustomUrlModel(req: CustomUrlImportRequest): Promise<string> {
    setDownloadProgress({
      modelId: "custom-download",
      downloadedBytes: 0,
      totalBytes: null,
      percent: 0,
    });
    try {
      const [modelId, updated] = await invoke<[string, ModelCatalogEntry[]]>(
        "download_custom_url_model",
        { request: req },
      );
      setModels(updated);
      return modelId;
    } finally {
      setDownloadProgress(null);
    }
  }

  async function handleUnloadWorker() {
    const updated = await invoke<WorkerStatusInfo>("unload_local_worker");
    setWorkerStatus(updated);
  }

  async function handleDownloadDiarization() {
    setDiarDownloading({ label: "starting download…", percent: 0 });
    try {
      const updated = await invoke<DiarizationStatus>("download_diarization_models");
      setDiarStatus(updated);
    } finally {
      setDiarDownloading(null);
    }
  }

  async function handleWindowAction(action: "minimize" | "maximize" | "hide") {
    try {
      const win = getCurrentWindow();
      if (action === "minimize") await win.minimize();
      else if (action === "maximize") await win.toggleMaximize();
      else await win.hide();
    } catch {
      // Browser preview outside Tauri
    }
  }

  const vramStatusLabel =
    status === "listening"
      ? "listening"
      : status === "transcribing"
        ? "transcribing…"
        : workerStatus.running
          ? `gpu · ${(workerStatus.device ?? "active").toLowerCase()}`
          : "0 mb vram · idle";

  const vramDotClass =
    status === "listening"
      ? "listening"
      : status === "transcribing"
        ? "transcribing"
        : workerStatus.running
          ? "gpu"
          : "idle";

  const activeEngine = resolveActiveEngineBadge({
    mode: settings.mode,
    gpuBackend: settings.gpuBackend,
    hasApiKey,
    workerRunning: workerStatus.running,
    workerDevice: workerStatus.device,
    lastEngineKind,
  });

  const activeStageIndex = STAGE_ORDER.indexOf(activeStage);

  return (
    <div className="editorial-shell">
      <header className="pill-dock-bar" data-tauri-drag-region>
        <div className="dock-left" data-tauri-drag-region>
          <span className="dock-brand dock-drag-pass">
            <strong className="dock-brand-en">kotha</strong>
            <span className="dock-brand-sep">·</span>
            <span className="dock-brand-bn" lang="bn">
              কথা
            </span>
          </span>
          <span className="dock-status-pill dock-drag-pass" title={vramStatusLabel}>
            <span className={`status-dot ${vramDotClass}`} />
            <span>{vramStatusLabel}</span>
          </span>
          <span
            className={`dock-engine-badge dock-drag-pass ${
              engineFallbackFlashing ? "is-fallback-flash" : ""
            }`}
            data-engine={activeEngine}
          >
            {activeEngine}
          </span>
          {settings.phoneticKeyboardEnabled && (
            <span
              className="dock-status-pill dock-drag-pass"
              title={`phonetic keyboard active (${formatHotkeyLabel(settings.phoneticHotkey)})`}
            >
              <span className="status-dot phonetic" />
              <span lang="bn">phonetic · বাংলা</span>
            </span>
          )}
        </div>

        <nav className="dock-center" aria-label="stages" data-tauri-drag-region>
          <div
            className="dock-pill-group"
            style={{ "--active-index": activeStageIndex } as React.CSSProperties}
          >
            <span className="dock-pill-slider" aria-hidden="true" />
            {STAGE_ORDER.map((id) => (
              <button
                key={id}
                type="button"
                className={`dock-pill ${activeStage === id ? "active" : ""}`}
                aria-current={activeStage === id ? "page" : undefined}
                onClick={() => setActiveStage(id)}
              >
                {STAGE_LABELS[id]}
              </button>
            ))}
          </div>
        </nav>

        <div className="dock-right" data-tauri-drag-region>
          <button
            type="button"
            className="dock-icon-pill"
            onClick={handleToggleTheme}
            aria-label={`switch to ${theme === "light" ? "dark" : "light"} mode`}
            title={`switch to ${theme === "light" ? "dark" : "light"} mode`}
          >
            {theme === "light" ? <MoonIcon size={14} /> : <SunIcon size={14} />}
          </button>

          <div className="win-controls">
            <button
              type="button"
              className="win-btn"
              onClick={() => handleWindowAction("minimize")}
              aria-label="minimize window"
            >
              <MinimizeIcon size={13} />
            </button>
            <button
              type="button"
              className="win-btn"
              onClick={() => handleWindowAction("maximize")}
              aria-label="maximize or restore window"
            >
              <MaximizeIcon size={12} />
            </button>
            <button
              type="button"
              className="win-btn win-btn-close"
              onClick={() => handleWindowAction("hide")}
              aria-label="hide to system tray"
              title="hide to system tray"
            >
              <DismissIcon size={13} />
            </button>
          </div>
        </div>
      </header>

      <main className="editorial-canvas">
        <section
          aria-hidden={activeStage !== "dictation"}
          inert={activeStage !== "dictation"}
          className={`canvas-stage ${stageStateClass("dictation")}`}
        >
          <div className="stage-scroll-inner stage-centered">
            <div className="stage-container">
              {bootError && (
                <InfoBar
                  severity="error"
                  message={`tauri backend unavailable: ${bootError}`}
                  onDismiss={() => setBootError(null)}
                />
              )}
              <DictationView
                status={status}
                hotkey={settings.hotkey}
                mode={settings.mode}
                gpuBackend={settings.gpuBackend}
                hasApiKey={hasApiKey}
                lastResult={lastResult}
                completedSeq={completedSeq}
                error={dictationError}
                onDismissError={() => setDictationError(null)}
                onToggle={handleToggleDictation}
                onGoToSettings={() => setActiveStage("settings")}
              />
            </div>
          </div>
        </section>

        <section
          aria-hidden={activeStage !== "meetings"}
          inert={activeStage !== "meetings"}
          className={`canvas-stage ${stageStateClass("meetings")}`}
        >
          <div className="stage-scroll-inner stage-centered">
            <div className="stage-container">
              <MeetingsView
                settings={settings}
                hasApiKey={hasApiKey}
                diarStatus={diarStatus}
                diarDownloading={diarDownloading}
                onDownloadDiarization={handleDownloadDiarization}
                onGoToSettings={() => setActiveStage("settings")}
              />
            </div>
          </div>
        </section>

        <section
          aria-hidden={activeStage !== "settings"}
          inert={activeStage !== "settings"}
          className={`canvas-stage ${stageStateClass("settings")}`}
        >
          <div className="stage-scroll-inner">
            <div className="stage-container stage-settings-container">
              <SettingsView
                settings={settings}
                hasApiKey={hasApiKey}
                models={models}
                downloadProgress={downloadProgress}
                workerStatus={workerStatus}
                diarStatus={diarStatus}
                diarDownloading={diarDownloading}
                onSaveSettings={handleSaveSettings}
                onSaveApiKey={handleSaveApiKey}
                onClearApiKey={handleClearApiKey}
                onDownloadModel={handleDownloadModel}
                onDeleteModel={handleDeleteModel}
                onImportCustomLocalModel={handleImportCustomLocalModel}
                onDownloadCustomUrlModel={handleDownloadCustomUrlModel}
                onUnloadWorker={handleUnloadWorker}
                onDownloadDiarization={handleDownloadDiarization}
              />

              <footer className="editorial-footer">
                <span className="mono-caption">
                  <span className="dock-brand-en">kotha</span> v{pkg.version} ·{" "}
                  <span className="dock-brand-bn" lang="bn">
                    কথা
                  </span>
                </span>
                <span className="mono-caption">pure rust · 0 mb vram idle</span>
              </footer>
            </div>
          </div>
        </section>
      </main>
    </div>
  );
}
