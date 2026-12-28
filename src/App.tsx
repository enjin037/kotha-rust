import { useEffect, useState } from "react";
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
  getResolvedTheme,
  persistThemeOverride,
  subscribeSystemAndStorageTheme,
  type ThemeChoice,
} from "./theme";
import type {
  AppSettings,
  DictationCompletedPayload,
  DictationErrorPayload,
  DictationEventPayload,
  DictationInterimPayload,
  DictationStatus,
  ModelCatalogEntry,
  ModelDownloadProgress,
  WorkerStatusInfo,
} from "./types";

type StageId = "dictation" | "meetings" | "settings";

const STAGE_ORDER: StageId[] = ["dictation", "meetings", "settings"];

const DEFAULT_SETTINGS: AppSettings = {
  mode: "auto",
  customVocabulary: [],
  hotkey: "Ctrl+Alt+Space",
  autoPaste: true,
  restoreClipboard: true,
  localModelId: "large-v3-turbo-q5_0",
  gpuBackend: "vulkan",
  workerIdleUnloadSecs: 300,
};

export default function App() {
  const [activeStage, setActiveStage] = useState<StageId>("dictation");
  const [theme, setTheme] = useState<ThemeChoice>(getResolvedTheme);
  const [status, setStatus] = useState<DictationStatus>("idle");
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [hasApiKey, setHasApiKey] = useState<boolean>(false);
  const [models, setModels] = useState<ModelCatalogEntry[]>([]);
  const [downloadProgress, setDownloadProgress] = useState<ModelDownloadProgress | null>(null);
  const [workerStatus, setWorkerStatus] = useState<WorkerStatusInfo>({
    running: false,
    device: null,
    modelPath: null,
  });
  const [interimText, setInterimText] = useState<string>("");
  const [lastResult, setLastResult] = useState<DictationCompletedPayload | null>(null);
  const [dictationError, setDictationError] = useState<string | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);

  useEffect(() => subscribeSystemAndStorageTheme(setTheme), []);

  useEffect(() => {
    const unlisteners: Array<() => void> = [];

    async function hydrate() {
      try {
        const [initialStatus, loadedSettings, keyPresent, catalog, worker] = await Promise.all([
          invoke<DictationStatus>("get_dictation_state"),
          invoke<AppSettings>("get_settings"),
          invoke<boolean>("has_api_key"),
          invoke<ModelCatalogEntry[]>("list_models"),
          invoke<WorkerStatusInfo>("get_worker_status"),
        ]);

        setStatus(initialStatus);
        setSettings(loadedSettings);
        setHasApiKey(keyPresent);
        setModels(catalog);
        setWorkerStatus(worker);

        unlisteners.push(
          await listen<DictationEventPayload>("dictation-state-changed", (event) => {
            setStatus(event.payload.status);
            if (event.payload.status === "listening") {
              setDictationError(null);
            }
          }),
          await listen<DictationInterimPayload>("dictation-interim", (event) => {
            setInterimText(event.payload.text);
          }),
          await listen<DictationCompletedPayload>("dictation-completed", async (event) => {
            setLastResult(event.payload);
            setInterimText("");
            setDictationError(null);
            const refreshed = await invoke<WorkerStatusInfo>("get_worker_status").catch(
              () => null,
            );
            if (refreshed) setWorkerStatus(refreshed);
          }),
          await listen<DictationErrorPayload>("dictation-error", (event) => {
            setDictationError(event.payload.message);
          }),
          await listen<ModelDownloadProgress>("model-download-progress", (event) => {
            setDownloadProgress(event.payload);
          }),
        );
      } catch (err) {
        setBootError(String(err));
      }
    }

    hydrate();
    return () => {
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
    const saved = await invoke<AppSettings>("save_settings", { newSettings: next });
    setSettings(saved);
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
    setDictationError(null);
  }

  async function handleClearApiKey() {
    await invoke("clear_api_key");
    setHasApiKey(false);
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

  async function handleUnloadWorker() {
    const updated = await invoke<WorkerStatusInfo>("unload_local_worker");
    setWorkerStatus(updated);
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
      ? "Listening"
      : status === "transcribing"
        ? "Transcribing…"
        : workerStatus.running
          ? `GPU · ${workerStatus.device ?? "active"}`
          : "0 MB VRAM · Idle";

  const vramDotClass =
    status === "listening"
      ? "listening"
      : status === "transcribing"
        ? "transcribing"
        : workerStatus.running
          ? "gpu"
          : "idle";

  return (
    <div className="editorial-shell">
      <header className="pill-dock-bar" data-tauri-drag-region>
        <div className="dock-left" data-tauri-drag-region>
          <span className="dock-brand dock-drag-pass">
            <strong>kotha</strong>
            <span className="dock-brand-sep">·</span>
            <span className="dock-brand-bn">কথা</span>
          </span>
          <span className="dock-status-pill dock-drag-pass" title={vramStatusLabel}>
            <span className={`status-dot ${vramDotClass}`} />
            <span>{vramStatusLabel}</span>
          </span>
        </div>

        <nav className="dock-center" aria-label="Stages" data-tauri-drag-region>
          <div className="dock-pill-group">
            <button
              type="button"
              className={`dock-pill ${activeStage === "dictation" ? "active" : ""}`}
              onClick={() => setActiveStage("dictation")}
            >
              Dictate
            </button>
            <button
              type="button"
              className={`dock-pill ${activeStage === "meetings" ? "active" : ""}`}
              onClick={() => setActiveStage("meetings")}
            >
              Meetings
            </button>
            <button
              type="button"
              className={`dock-pill ${activeStage === "settings" ? "active" : ""}`}
              onClick={() => setActiveStage("settings")}
            >
              Settings
            </button>
          </div>
        </nav>

        <div className="dock-right" data-tauri-drag-region>
          <button
            type="button"
            className="dock-icon-pill"
            onClick={handleToggleTheme}
            aria-label={`Switch to ${theme === "light" ? "dark" : "light"} mode`}
            title={`Switch to ${theme === "light" ? "dark" : "light"} mode`}
          >
            {theme === "light" ? <MoonIcon size={14} /> : <SunIcon size={14} />}
          </button>

          <div className="win-controls">
            <button
              type="button"
              className="win-btn"
              onClick={() => handleWindowAction("minimize")}
              aria-label="Minimize window"
            >
              <MinimizeIcon size={13} />
            </button>
            <button
              type="button"
              className="win-btn"
              onClick={() => handleWindowAction("maximize")}
              aria-label="Maximize or restore window"
            >
              <MaximizeIcon size={12} />
            </button>
            <button
              type="button"
              className="win-btn win-btn-close"
              onClick={() => handleWindowAction("hide")}
              aria-label="Hide to system tray"
              title="Hide to system tray"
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
                  message={`Tauri backend unavailable: ${bootError}`}
                  onDismiss={() => setBootError(null)}
                />
              )}
              <DictationView
                status={status}
                hotkey={settings.hotkey}
                mode={settings.mode}
                hasApiKey={hasApiKey}
                interimText={interimText}
                lastResult={lastResult}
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
                hasApiKey={hasApiKey}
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
                onSaveSettings={handleSaveSettings}
                onSaveApiKey={handleSaveApiKey}
                onClearApiKey={handleClearApiKey}
                onDownloadModel={handleDownloadModel}
                onDeleteModel={handleDeleteModel}
                onUnloadWorker={handleUnloadWorker}
              />

              <footer className="editorial-footer">
                <span className="mono-caption">kotha v{pkg.version} · কথা</span>
                <span className="mono-caption">pure rust · 0 mb vram idle</span>
              </footer>
            </div>
          </div>
        </section>
      </main>
    </div>
  );
}
