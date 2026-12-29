import { useEffect, useState } from "react";
import pkg from "../package.json";
import { KothaBridgeProvider, useKothaBridge, useKothaSnapshot } from "./bridgeContext";
import { DictationView } from "./components/DictationView";
import { DismissIcon, MaximizeIcon, MinimizeIcon, MoonIcon, SunIcon } from "./components/Icons";
import { InfoBar } from "./components/InfoBar";
import { MeetingsView } from "./components/MeetingsView";
import { SettingsView } from "./components/SettingsView";
import { createTauriBridge } from "./tauriTransport";
import {
  applyBodyFont,
  getResolvedTheme,
  persistThemeOverride,
  subscribeSystemAndStorageTheme,
  type ThemeChoice,
} from "./theme";
import { formatHotkeyLabel } from "./utils";

type StageId = "dictation" | "meetings" | "settings";

const STAGE_ORDER: StageId[] = ["dictation", "meetings", "settings"];

const STAGE_LABELS: Record<StageId, string> = {
  dictation: "dictate",
  meetings: "meetings",
  settings: "settings",
};

function EditorialShell() {
  const bridge = useKothaBridge();
  const {
    bootError,
    settings,
    engineFallbackFlashing,
    fallbackFlashSeq,
    activeEngine,
    vramStatusLabel,
    vramDotClass,
  } = useKothaSnapshot();
  const [activeStage, setActiveStage] = useState<StageId>("dictation");
  const [theme, setTheme] = useState<ThemeChoice>(getResolvedTheme);

  useEffect(() => subscribeSystemAndStorageTheme(setTheme), []);

  useEffect(() => {
    applyBodyFont(settings.bodyFontPreset, settings.customBodyFont);
  }, [settings.bodyFontPreset, settings.customBodyFont]);

  useEffect(() => {
    void bridge.hydrate();
    return () => {
      bridge.dispose();
    };
  }, [bridge]);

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
            key={engineFallbackFlashing ? `fallback-${fallbackFlashSeq}` : "engine-idle"}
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
              onClick={() => void bridge.windowAction("minimize")}
              aria-label="minimize window"
            >
              <MinimizeIcon size={13} />
            </button>
            <button
              type="button"
              className="win-btn"
              onClick={() => void bridge.windowAction("maximize")}
              aria-label="maximize or restore window"
            >
              <MaximizeIcon size={12} />
            </button>
            <button
              type="button"
              className="win-btn win-btn-close"
              onClick={() => void bridge.windowAction("hide")}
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
                  onDismiss={() => bridge.clearBootError()}
                />
              )}
              <DictationView onGoToSettings={() => setActiveStage("settings")} />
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
              <MeetingsView onGoToSettings={() => setActiveStage("settings")} />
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
              <SettingsView />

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

export default function App() {
  const [bridge] = useState(() => createTauriBridge());
  return (
    <KothaBridgeProvider bridge={bridge}>
      <EditorialShell />
    </KothaBridgeProvider>
  );
}
