import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { DictationView } from "./components/DictationView";
import { MeetingsView } from "./components/MeetingsView";
import { SettingsView } from "./components/SettingsView";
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

type Tab = "dictation" | "meetings" | "settings";

const DEFAULT_SETTINGS: AppSettings = {
  mode: "auto",
  customVocabulary: [],
  hotkey: "Ctrl+Alt+Space",
  autoPaste: true,
  restoreClipboard: true,
  localModelId: "large-v3-turbo-q5_0",
  workerIdleUnloadSecs: 300,
};

export default function App() {
  const [activeTab, setActiveTab] = useState<Tab>("dictation");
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
            const refreshed = await invoke<WorkerStatusInfo>("get_worker_status").catch(() => null);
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

  async function handleToggleDictation() {
    setDictationError(null);
    const next = await invoke<DictationStatus>("toggle_dictation");
    setStatus(next);
  }

  async function handleSaveSettings(next: AppSettings) {
    const saved = await invoke<AppSettings>("save_settings", { newSettings: next });
    setSettings(saved);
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

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark">ক</div>
          <div>
            <h1>Kotha</h1>
            <span className="brand-sub">কথা · v0.1.0</span>
          </div>
        </div>

        <nav className="nav">
          <button
            type="button"
            className={`nav-item ${activeTab === "dictation" ? "active" : ""}`}
            onClick={() => setActiveTab("dictation")}
          >
            Dictation
          </button>
          <button
            type="button"
            className={`nav-item ${activeTab === "meetings" ? "active" : ""}`}
            onClick={() => setActiveTab("meetings")}
          >
            Meetings
          </button>
          <button
            type="button"
            className={`nav-item ${activeTab === "settings" ? "active" : ""}`}
            onClick={() => setActiveTab("settings")}
          >
            Settings
          </button>
        </nav>

        <div className="sidebar-footer">
          <div className="tray-hint">
            <span className={`status-dot ${status}`} />
            <span>
              {status === "listening"
                ? "Listening…"
                : status === "transcribing"
                  ? "Transcribing…"
                  : workerStatus.running
                    ? `Local GPU (${workerStatus.device ?? "active"})`
                    : "Idle · 0 MB VRAM"}
            </span>
          </div>
        </div>
      </aside>

      <main className="content">
        {bootError && (
          <div className="alert alert-error">
            Tauri backend unavailable: {bootError}
          </div>
        )}

        {activeTab === "dictation" && (
          <DictationView
            status={status}
            hotkey={settings.hotkey}
            mode={settings.mode}
            hasApiKey={hasApiKey}
            interimText={interimText}
            lastResult={lastResult}
            error={dictationError}
            onToggle={handleToggleDictation}
            onGoToSettings={() => setActiveTab("settings")}
          />
        )}

        {activeTab === "meetings" && <MeetingsView hasApiKey={hasApiKey} />}

        {activeTab === "settings" && (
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
        )}
      </main>
    </div>
  );
}
