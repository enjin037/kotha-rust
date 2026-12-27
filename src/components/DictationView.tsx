import type {
  DictationCompletedPayload,
  DictationStatus,
  TranscriptionMode,
} from "../types";

interface DictationViewProps {
  status: DictationStatus;
  hotkey: string;
  mode: TranscriptionMode;
  hasApiKey: boolean;
  interimText: string;
  lastResult: DictationCompletedPayload | null;
  error: string | null;
  onToggle: () => void;
  onGoToSettings: () => void;
}

const MODE_LABELS: Record<TranscriptionMode, string> = {
  auto: "Auto (Gemini Live → Unary → Local Vulkan)",
  cloud: "Cloud Streaming (0 MB VRAM)",
  local: "Local Offline (Vulkan GPU / CPU)",
};

export function DictationView({
  status,
  hotkey,
  mode,
  hasApiKey,
  interimText,
  lastResult,
  error,
  onToggle,
  onGoToSettings,
}: DictationViewProps) {
  const isListening = status === "listening";
  const isTranscribing = status === "transcribing";

  return (
    <section className="panel">
      <div className="panel-header">
        <div>
          <h2>Live Dictation</h2>
          <p className="muted">
            Bangladeshi বাংলা + English mixed-script voice typing anywhere on Windows.
          </p>
        </div>
        <span className={`status-pill ${status}`}>
          <span className="status-dot" />
          {isListening ? "Listening…" : isTranscribing ? "Transcribing…" : "Idle"}
        </span>
      </div>

      {error && <div className="alert alert-error">{error}</div>}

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
            ? "Listening — press hotkey again to stop & paste"
            : isTranscribing
              ? "Finalizing transcript…"
              : "Ready for voice dictation"}
        </h3>
        <p className="muted">
          Press <kbd>{hotkey}</kbd> from any app, or click below. Streaming uses{" "}
          <code>gemini-transcribe-live-1</code> with 0 MB local VRAM.
        </p>

        {interimText && (
          <div className="live-preview">
            <span className="info-label">Live Preview</span>
            <p>{interimText}</p>
          </div>
        )}

        <div className="hero-actions">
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

      {lastResult && (
        <div className="card">
          <div className="card-header">
            <h3>Last Transcript</h3>
            <span className="badge badge-ok">
              {lastResult.backend} · {lastResult.latencyMs} ms
            </span>
          </div>
          <p className="transcript-text">{lastResult.text}</p>
        </div>
      )}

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
    </section>
  );
}
