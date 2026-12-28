import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { DictationView } from "./components/DictationView";
import { InfoBar } from "./components/FluentControls";
import { DismissIcon, MaximizeIcon, MinimizeIcon, MoonIcon, SunIcon } from "./components/Icons";
import { MeetingsView } from "./components/MeetingsView";
import { SettingsView } from "./components/SettingsView";
import type {
  AppSettings,
  DictationAudioLevelPayload,
  DictationCompletedPayload,
  DictationErrorPayload,
  DictationEventPayload,
  DictationInterimPayload,
  DictationStatus,
  ModelCatalogEntry,
  ModelDownloadProgress,
  WorkerStatusInfo,
} from "./types";

type SectionId = "dictation" | "meetings" | "settings";
type ThemeChoice = "light" | "dark";

const SECTION_ORDER: SectionId[] = ["dictation", "meetings", "settings"];

const DEFAULT_SETTINGS: AppSettings = {
  mode: "auto",
  customVocabulary: [],
  hotkey: "Ctrl+Alt+Space",
  autoPaste: true,
  restoreClipboard: true,
  localModelId: "large-v3-turbo-q5_0",
  workerIdleUnloadSecs: 300,
};

function getInitialTheme(): ThemeChoice {
  const stored = window.localStorage.getItem("kotha-theme");
  if (stored === "light" || stored === "dark") return stored;
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}

export default function App() {
  const [activeSection, setActiveSection] = useState<SectionId>("dictation");
  const [theme, setTheme] = useState<ThemeChoice>(getInitialTheme);
  const [status, setStatus] = useState<DictationStatus>("idle");
  const [audioLevel, setAudioLevel] = useState<number>(0);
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

  const scrollRef = useRef<HTMLDivElement | null>(null);
  const dictationRef = useRef<HTMLDivElement | null>(null);
  const meetingsRef = useRef<HTMLDivElement | null>(null);
  const settingsRef = useRef<HTMLDivElement | null>(null);
  const programmaticScrollTimer = useRef<number | null>(null);

  useEffect(() => {
    document.documentElement.setAttribute("data-theme", theme);
    window.localStorage.setItem("kotha-theme", theme);
  }, [theme]);

  useEffect(() => {
    const root = scrollRef.current;
    if (!root) return;

    const entries: Array<[SectionId, HTMLElement | null]> = [
      ["dictation", dictationRef.current],
      ["meetings", meetingsRef.current],
      ["settings", settingsRef.current],
    ];

    const observer = new IntersectionObserver(
      (observed) => {
        if (programmaticScrollTimer.current !== null) return;
        const best = observed
          .filter((entry) => entry.isIntersecting)
          .sort((a, b) => b.intersectionRatio - a.intersectionRatio)[0];
        if (best && best.intersectionRatio >= 0.45) {
          const next = best.target.getAttribute("data-section") as SectionId | null;
          if (next) setActiveSection(next);
        }
      },
      {
        root,
        threshold: [0.45, 0.65, 0.85],
      },
    );

    for (const [, el] of entries) {
      if (el) observer.observe(el);
    }

    return () => observer.disconnect();
  }, []);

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
            } else {
              setAudioLevel(0);
            }
          }),
          await listen<DictationInterimPayload>("dictation-interim", (event) => {
            setInterimText(event.payload.text);
          }),
          await listen<DictationAudioLevelPayload>("dictation-audio-level", (event) => {
            setAudioLevel(event.payload.level);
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

  function scrollToSection(section: SectionId) {
    setActiveSection(section);
    if (programmaticScrollTimer.current !== null) {
      window.clearTimeout(programmaticScrollTimer.current);
    }
    programmaticScrollTimer.current = window.setTimeout(() => {
      programmaticScrollTimer.current = null;
    }, 620);

    const target =
      section === "dictation"
        ? dictationRef.current
        : section === "meetings"
          ? meetingsRef.current
          : settingsRef.current;

    if (target && scrollRef.current) {
      scrollRef.current.scrollTo({
        top: target.offsetTop,
        behavior: "smooth",
      });
    }
  }

  function stageStateClass(id: SectionId): string {
    const activeIdx = SECTION_ORDER.indexOf(activeSection);
    const idx = SECTION_ORDER.indexOf(id);
    if (idx === activeIdx) return "is-active";
    return idx < activeIdx ? "is-above" : "is-below";
  }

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
          <span className="dock-brand" data-tauri-drag-region>
            <strong>Kotha</strong>
            <span className="dock-brand-bn">কথা</span>
          </span>
          <span className="dock-status-pill" title={vramStatusLabel}>
            <span className={`status-dot ${vramDotClass}`} />
            <span>{vramStatusLabel}</span>
          </span>
        </div>

        <nav className="dock-center" aria-label="Stages">
          <div className="dock-pill-group">
            <button
              type="button"
              className={`dock-pill ${activeSection === "dictation" ? "active" : ""}`}
              onClick={() => scrollToSection("dictation")}
            >
              Dictate
            </button>
            <button
              type="button"
              className={`dock-pill ${activeSection === "meetings" ? "active" : ""}`}
              onClick={() => scrollToSection("meetings")}
            >
              Meetings
            </button>
            <button
              type="button"
              className={`dock-pill ${activeSection === "settings" ? "active" : ""}`}
              onClick={() => scrollToSection("settings")}
            >
              Settings
            </button>
          </div>
        </nav>

        <div className="dock-right" data-tauri-drag-region>
          <button
            type="button"
            className="dock-icon-pill"
            onClick={() => setTheme((t) => (t === "light" ? "dark" : "light"))}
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

      <main className="editorial-canvas" ref={scrollRef}>
        <section
          ref={dictationRef}
          data-section="dictation"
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
                audioLevel={audioLevel}
                hotkey={settings.hotkey}
                mode={settings.mode}
                hasApiKey={hasApiKey}
                interimText={interimText}
                lastResult={lastResult}
                error={dictationError}
                onDismissError={() => setDictationError(null)}
                onToggle={handleToggleDictation}
                onGoToSettings={() => scrollToSection("settings")}
              />
            </div>
          </div>
        </section>

        <section
          ref={meetingsRef}
          data-section="meetings"
          className={`canvas-stage ${stageStateClass("meetings")}`}
        >
          <div className="stage-scroll-inner stage-centered">
            <div className="stage-container">
              <MeetingsView
                hasApiKey={hasApiKey}
                onGoToSettings={() => scrollToSection("settings")}
              />
            </div>
          </div>
        </section>

        <section
          ref={settingsRef}
          data-section="settings"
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
                <span className="mono-caption">kotha v0.3.0 · কথা</span>
                <span className="mono-caption">pure rust · 0 mb vram idle</span>
              </footer>
            </div>
          </div>
        </section>
      </main>
    </div>
  );
}
