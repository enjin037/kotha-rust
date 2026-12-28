import { useState } from "react";
import type {
  DictationCompletedPayload,
  DictationStatus,
  TranscriptionMode,
} from "../types";
import { InfoBar, KeycapCombo, SettingsCard } from "./FluentControls";
import { CheckIcon, ChipIcon, CopyIcon, KeyIcon, MicIcon } from "./Icons";

interface DictationViewProps {
  status: DictationStatus;
  audioLevel: number;
  hotkey: string;
  mode: TranscriptionMode;
  hasApiKey: boolean;
  interimText: string;
  lastResult: DictationCompletedPayload | null;
  error: string | null;
  onDismissError: () => void;
  onToggle: () => void;
  onGoToSettings: () => void;
}

const MODE_LABELS: Record<TranscriptionMode, string> = {
  auto: "Auto (Gemini Live → Unary → Local Vulkan)",
  cloud: "Cloud Streaming (0 MB VRAM)",
  local: "Local Offline (Vulkan GPU / CPU)",
};

const HERO_BAR_WEIGHTS = [0.42, 0.78, 1.0, 0.72, 0.45];

export function DictationView({
  status,
  audioLevel,
  hotkey,
  mode,
  hasApiKey,
  interimText,
  lastResult,
  error,
  onDismissError,
  onToggle,
  onGoToSettings,
}: DictationViewProps) {
  const [copied, setCopied] = useState(false);

  const isListening = status === "listening";
  const isTranscribing = status === "transcribing";

  async function handleCopyLast() {
    if (!lastResult?.text) return;
    try {
      await navigator.clipboard.writeText(lastResult.text);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1800);
    } catch {
      // Clipboard API may be unavailable in restricted contexts
    }
  }

  return (
    <section className="page">
      <header className="page-header">
        <div>
          <h2>Dictation</h2>
          <p className="page-subtitle">
            Bangladeshi বাংলা + English mixed-script voice typing anywhere on Windows.
          </p>
        </div>
        <span className={`status-badge ${status}`}>
          <span className={`status-dot ${status}`} />
          {isListening ? "Listening" : isTranscribing ? "Transcribing…" : "Idle"}
        </span>
      </header>

      {error && <InfoBar severity="error" message={error} onDismiss={onDismissError} />}

      <div className={`hero-island ${isListening ? "is-listening" : ""}`}>
        <div className="hero-top">
          <div className={`hero-mic-badge ${status}`}>
            {isListening ? (
              <div className="hero-mini-wave" aria-hidden="true">
                {HERO_BAR_WEIGHTS.map((w, idx) => {
                  const h = Math.round(5 + Math.min(1, Math.max(0.12, audioLevel * w)) * 17);
                  return <span key={idx} style={{ height: `${h}px` }} />;
                })}
              </div>
            ) : (
              <MicIcon size={22} />
            )}
          </div>

          <div className="hero-copy">
            <h3>
              {isListening
                ? "Listening — press shortcut again to stop & paste"
                : isTranscribing
                  ? "Finalizing transcript…"
                  : "Ready for voice dictation"}
            </h3>
            <p className="muted">
              Press <KeycapCombo combo={hotkey} /> from any app to show the floating HUD pill
              without losing focus.
            </p>
          </div>

          <div className="hero-cta">
            <button
              type="button"
              className={isListening ? "btn btn-danger" : "btn btn-primary"}
              onClick={onToggle}
              disabled={isTranscribing}
            >
              {isListening
                ? "Stop & Paste"
                : isTranscribing
                  ? "Transcribing…"
                  : "Start Listening"}
            </button>
          </div>
        </div>

        {interimText && (
          <div className="interim-strip" lang="bn">
            <span className="interim-label">Live</span>
            <p className="interim-text">{interimText}</p>
          </div>
        )}
      </div>

      {lastResult && (
        <div className="surface-card">
          <div className="surface-card-header">
            <div className="surface-card-heading">
              <h3>Last Transcript</h3>
              <span className="pill-meta">
                {lastResult.backend} · {lastResult.latencyMs} ms
              </span>
            </div>
            <button
              type="button"
              className="btn btn-secondary btn-sm btn-with-icon"
              onClick={handleCopyLast}
            >
              {copied ? <CheckIcon size={14} /> : <CopyIcon size={14} />}
              <span>{copied ? "Copied" : "Copy"}</span>
            </button>
          </div>
          <p className="transcript-body" lang="bn">
            {lastResult.text}
          </p>
        </div>
      )}

      <div className="section-group">
        <div className="section-label">Active Configuration</div>
        <div className="settings-stack">
          <SettingsCard
            icon={<ChipIcon size={18} />}
            title="Active Engine Mode"
            description={MODE_LABELS[mode]}
            action={
              <button
                type="button"
                className="btn btn-secondary btn-sm"
                onClick={onGoToSettings}
              >
                Change
              </button>
            }
          />
          <SettingsCard
            icon={<KeyIcon size={18} />}
            title="Gemini API Key"
            description={
              hasApiKey
                ? "Stored securely in Windows Credential Manager"
                : "Not configured — add a key for 0 MB VRAM cloud streaming"
            }
            action={
              hasApiKey ? (
                <span className="pill-status pill-status-ok">Configured</span>
              ) : (
                <button
                  type="button"
                  className="btn btn-primary btn-sm"
                  onClick={onGoToSettings}
                >
                  Configure
                </button>
              )
            }
          />
        </div>
      </div>
    </section>
  );
}
