import { useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import type {
  DictationAudioLevelPayload,
  DictationCompletedPayload,
  DictationStatus,
  TranscriptionMode,
} from "../types";
import { InfoBar } from "./InfoBar";
import { ArrowRightIcon, CheckIcon, CopyIcon } from "./Icons";
import { VoiceOrb } from "./VoiceOrb";
import { splitInterimWords } from "../utils";

interface DictationViewProps {
  status: DictationStatus;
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

const MODE_TAG: Record<TranscriptionMode, string> = {
  auto: "Auto · Live Cloud → Local",
  cloud: "Cloud · 0 MB VRAM",
  local: "Local · Vulkan GPU",
};

export function DictationView({
  status,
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
  const [audioLevel, setAudioLevel] = useState(0);

  const isListening = status === "listening";
  const isTranscribing = status === "transcribing";

  // Subscribe to 20 Hz RMS audio levels only while listening so App/Meetings/Settings never re-render.
  useEffect(() => {
    if (!isListening) {
      setAudioLevel(0);
      return;
    }
    let active = true;
    let unlisten: (() => void) | null = null;
    listen<DictationAudioLevelPayload>("dictation-audio-level", (event) => {
      if (active) setAudioLevel(event.payload.level);
    }).then((fn) => {
      if (active) unlisten = fn;
      else fn();
    });
    return () => {
      active = false;
      if (unlisten) unlisten();
    };
  }, [isListening]);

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

  const interim = splitInterimWords(interimText);

  return (
    <div className="editorial-section hero-section">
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

          <div className="hero-quiet-meta">
            <button
              type="button"
              className={`tactile-chip chip-sm ${!hasApiKey && mode !== "local" ? "chip-sun" : ""}`}
              onClick={onGoToSettings}
              title="Open Settings to change engine mode or API key"
            >
              <span>
                {!hasApiKey && mode !== "local" ? "Configure Gemini Key or Local Model" : MODE_TAG[mode]}
              </span>
              <ArrowRightIcon size={12} />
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
            {isListening && interim.hasText ? (
              <p className="live-stream-text">
                {interim.lead && <span className="ink-strong">{interim.lead} </span>}
                <span className="ink-muted">{interim.tail}</span>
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
            <button type="button" className="tactile-chip chip-sm" onClick={handleCopyLast}>
              {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
              <span>{copied ? "Copied" : "Copy"}</span>
            </button>
          </div>
          <p className="transcript-body" lang="bn">
            {lastResult.text}
          </p>
        </div>
      )}
    </div>
  );
}
