import { useState } from "react";
import type {
  DictationCompletedPayload,
  DictationStatus,
  TranscriptionMode,
} from "../types";
import { InfoBar } from "./FluentControls";
import { ArrowRightIcon, CheckIcon, CopyIcon } from "./Icons";
import { VoiceOrb } from "./VoiceOrb";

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
  onModeChange: (mode: TranscriptionMode) => void;
  onGoToSettings: () => void;
}

const MODE_CHIPS: Array<{ value: TranscriptionMode; label: string; hint: string }> = [
  { value: "auto", label: "Auto", hint: "Live cloud → Unary → Local Vulkan" },
  { value: "cloud", label: "Cloud", hint: "gemini-transcribe-live-1 · 0 MB VRAM" },
  { value: "local", label: "Local GPU", hint: "Offline whisper-rs · Vulkan" },
];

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
  onModeChange,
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
      // Clipboard API may be unavailable
    }
  }

  const trimmedInterim = interimText.trim();
  const interimWords = trimmedInterim ? trimmedInterim.split(/\s+/) : [];
  const solidPart = interimWords.length > 2 ? interimWords.slice(0, -2).join(" ") : "";
  const softPart = interimWords.length > 2 ? interimWords.slice(-2).join(" ") : trimmedInterim;

  return (
    <section className="editorial-section hero-section">
      {error && <InfoBar severity="error" message={error} onDismiss={onDismissError} />}

      <div className="hero-grid">
        <div className="hero-left">
          <div className="section-eyebrow">
            <span className="eyebrow-num">01</span>
            <span>Live Dictation</span>
          </div>

          <h1 className="editorial-headline">
            <span className="ink-strong">
              {isListening
                ? "Listening now."
                : isTranscribing
                  ? "Finalizing words."
                  : "Speak naturally."}
            </span>{" "}
            <span className="ink-muted">
              Bangladeshi বাংলা + English mixed-script, pasted straight to your cursor.
            </span>
          </h1>

          <div className="hero-cta-row">
            <button
              type="button"
              className={`cta-pill ${isListening ? "cta-pill-danger" : "cta-pill-primary"}`}
              onClick={onToggle}
              disabled={isTranscribing}
            >
              {isListening
                ? "Stop & Paste"
                : isTranscribing
                  ? "Transcribing…"
                  : "Start Listening"}
            </button>

            <span className="mono-chip" title="Global shortcut anywhere on Windows">
              {hotkey.replace(/\+/g, " + ")}
            </span>
          </div>

          <div className="flow-chip-row" aria-label="Engine mode">
            {MODE_CHIPS.map((opt) => (
              <button
                key={opt.value}
                type="button"
                className={`tactile-chip ${mode === opt.value ? "is-active" : ""}`}
                onClick={() => onModeChange(opt.value)}
                title={opt.hint}
              >
                {opt.label}
              </button>
            ))}

            <button
              type="button"
              className={`tactile-chip ${hasApiKey ? "chip-lilac" : "chip-sun"}`}
              onClick={onGoToSettings}
            >
              <span>{hasApiKey ? "Gemini Key Ready" : "Add Gemini Key"}</span>
              {!hasApiKey && <ArrowRightIcon size={12} />}
            </button>
          </div>
        </div>

        <div className="hero-right">
          <div className="orb-stage">
            <VoiceOrb
              status={status}
              audioLevel={audioLevel}
              size="hero"
              onClick={onToggle}
              disabled={isTranscribing}
            />
          </div>

          <div className="orb-commentary" lang="bn">
            {isListening && trimmedInterim ? (
              <p className="live-stream-text">
                {solidPart && <span className="ink-strong">{solidPart} </span>}
                <span className="ink-muted">{softPart}</span>
              </p>
            ) : isListening ? (
              <p className="orb-caption">
                <span className="ink-strong">Listening…</span>{" "}
                <span className="ink-muted">
                  Speak in বাংলা or English. Tap the orb or press {hotkey} to paste.
                </span>
              </p>
            ) : isTranscribing ? (
              <p className="orb-caption">
                <span className="ink-strong">Shaping transcript…</span>{" "}
                <span className="ink-muted">Delivering via modifier-safe paste.</span>
              </p>
            ) : (
              <p className="orb-caption">
                <span className="ink-strong">0 MB VRAM at rest.</span>{" "}
                <span className="ink-muted">
                  Tap the orb or press {hotkey} from any app to summon the floating HUD.
                </span>
              </p>
            )}
          </div>
        </div>
      </div>

      {lastResult && (
        <div className="wash-card transcript-card">
          <div className="wash-card-header">
            <div className="wash-card-meta">
              <span className="wash-card-title">Last Transcript</span>
              <span className="accent-tag tag-lilac">
                {lastResult.backend} · {lastResult.latencyMs} ms
              </span>
            </div>
            <button
              type="button"
              className="tactile-chip chip-sm"
              onClick={handleCopyLast}
            >
              {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
              <span>{copied ? "Copied" : "Copy"}</span>
            </button>
          </div>
          <p className="transcript-body" lang="bn">
            {lastResult.text}
          </p>
        </div>
      )}
    </section>
  );
}
