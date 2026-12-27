import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { DictationView } from "./components/DictationView";
import { MeetingsView } from "./components/MeetingsView";
import { SettingsView } from "./components/SettingsView";
import type { AppSettings, DictationEventPayload, DictationStatus } from "./types";

type Tab = "dictation" | "meetings" | "settings";

const DEFAULT_SETTINGS: AppSettings = {
  mode: "auto",
  customVocabulary: [],
  hotkey: "Ctrl+Alt+Space",
};

export default function App() {
  const [activeTab, setActiveTab] = useState<Tab>("dictation");
  const [status, setStatus] = useState<DictationStatus>("idle");
  const [settings, setSettings] = useState<AppSettings>(DEFAULT_SETTINGS);
  const [hasApiKey, setHasApiKey] = useState<boolean>(false);
  const [bootError, setBootError] = useState<string | null>(null);

  useEffect(() => {
    let unlisten: (() => void) | undefined;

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

        unlisten = await listen<DictationEventPayload>(
          "dictation-state-changed",
          (event) => {
            setStatus(event.payload.status);
          },
        );
      } catch (err) {
        setBootError(String(err));
      }
    }

    hydrate();
    return () => {
      if (unlisten) unlisten();
    };
  }, []);

  async function handleToggleDictation() {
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
            <span className="brand-sub">কথা · v0.1</span>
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
            <span className={`status-dot ${status === "listening" ? "listening" : "idle"}`} />
            <span>{status === "listening" ? "Listening…" : "Minimizes to tray"}</span>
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
