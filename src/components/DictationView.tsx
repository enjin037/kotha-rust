import type { DictationStatus, TranscriptionMode } from "../types";

interface DictationViewProps {
  status: DictationStatus;
  hotkey: string;
  mode: TranscriptionMode;
  hasApiKey: boolean;
  onToggle: () => void;
  onGoToSettings: () => void;
}

const MODE_LABELS: Record<TranscriptionMode, string> = {
  auto: "Auto (Cloud Streaming → Local Vulkan Fallback)",
  cloud: "Cloud Streaming (0 MB VRAM)",
  local: "Local Offline (Vulkan GPU / CPU)",
};

export function DictationView({
  status,
  hotkey,
  mode,
  hasApiKey,
  onToggle,
  onGoToSettings,
}: DictationViewProps) {
  const isListening = status === "listening";

  return (
    <section className="panel">
      <div className="panel-header">
        <div>
          <h2>Live Dictation</h2>
          <p className="muted">
            Bangladeshi বাংলা + English mixed-script voice typing anywhere on Windows.
          </p>
        </div>
        <span className={`status-pill ${isListening ? "listening" : "idle"}`}>
          <span className="status-dot" />
          {isListening ? "Listening…" : "Idle"}
        </span>
      </div>

      <div className={`hero-card ${isListening ? "active" : ""}`}>
        <div className="waveform-badge" aria-hidden="true">
          <span />
          <span />
          <span />
          <span />
          <span />
        </div>
        <h3>
          {isListening
            ? "Dictation active — press hotkey again to stop"
            : "Ready for voice dictation"}
        </h3>
        <p className="muted">
          Press <kbd>{hotkey}</kbd> from any app, or use the button below to test the global
          state toggle.
        </p>

        <div className="hero-actions">
          <button
            type="button"
            className={isListening ? "btn btn-danger" : "btn btn-primary"}
            onClick={onToggle}
          >
            {isListening ? "Stop Listening" : "Start Listening"}
          </button>
        </div>
      </div>

      <div className="info-grid">
        <div className="info-card">
          <span className="info-label">Active Engine Mode</span>
          <strong>{MODE_LABELS[mode]}</strong>
        </div>
        <div className="info-card">
          <span className="info-label">Gemini API Key</span>
          <div className="inline-row">
            <strong>{hasApiKey ? "Stored in Windows Credential Manager" : "Not configured"}</strong>
            {!hasApiKey && (
              <button type="button" className="btn-link" onClick={onGoToSettings}>
                Configure →
              </button>
            )}
          </div>
        </div>
      </div>

      <div className="phase-note">
        <strong>Phase 1 Skeleton Active:</strong> Global hotkey (<kbd>{hotkey}</kbd>), system
        tray indicator, and Credential Manager storage are live. Phase 2 will connect{" "}
        <code>cpal</code> 16 kHz microphone streaming, <code>gemini-transcribe-live-1</code>{" "}
        WebSocket transcription, and Win32 auto-paste.
      </div>
    </section>
  );
}
