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
} from "./types";

type Tab = "dictation" | "meetings" | "settings";

const DEFAULT_SETTINGS: AppSettings = {
  mode: "auto",
  customVocabulary: [],
  hotkey: "Ctrl+Alt+Space",
  autoPaste: true,
  restoreClipboard: true,
};

export default function App() {
  const [activeTab, setActiveTab] = useState<Tab>("dictation");
  const [status, setStatus] = useState<DictationStatus>("idle");
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [hasApiKey, setHasApiKey] = useState<boolean>(false);
  const [interimText, setInterimText] = useState<string>("");
  const [lastResult, setLastResult] = useState<DictationCompletedPayload | null>(null);
  const [dictationError, setDictationError] = useState<string | null>(null);
  const [bootError, setBootError] = useState<string | null>(null);

  useEffect(() => {
    const unlisteners: Array<() => void> = [];

    async function hydrate() {
      try {
        const [initialStatus, loadedSettings, keyPresent] = await Promise.all([
          invoke<DictationStatus>("get_dictation_state"),
          invoke<AppSettings>("get_settings"),
          invoke<boolean>("has_api_key"),
        ]);
        setStatus(initialStatus);
        setSettings(loadedSettings);
        setHasApiKey(keyPresent);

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
          await listen<DictationCompletedPayload>("dictation-completed", (event) => {
            setLastResult(event.payload);
            setInterimText("");
            setDictationError(null);
          }),
          await listen<DictationErrorPayload>("dictation-error", (event) => {
            setDictationError(event.payload.message);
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

  return (
    <div className="app-shell">
      <aside className="sidebar">
        <div className="brand">
          <div className="brand-mark">ক</div>
          <div>
            <h1>Kotha</h1>
            <span className="brand-sub">কথা · v0.2</span>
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
                  : "Minimizes to tray"}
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

        {activeTab === "meetings" && <MeetingsView />}

        {activeTab === "settings" && (
          <SettingsView
            settings={settings}
            hasApiKey={hasApiKey}
            onSaveSettings={handleSaveSettings}
            onSaveApiKey={handleSaveApiKey}
            onClearApiKey={handleClearApiKey}
          />
        )}
      </main>
    </div>
  );
}
