import { useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import type {
  DictationAudioLevelPayload,
  DictationCompletedPayload,
  DictationStatus,
  GpuBackend,
  TranscriptionMode,
} from "../types";
import { STAGE_QUOTES, formatHotkeyLabel } from "../utils";
import { ArrowRightIcon, CheckIcon, CopyIcon } from "./Icons";
import { InfoBar } from "./InfoBar";
import { VoiceOrb } from "./VoiceOrb";

interface DictationViewProps {
  status: DictationStatus;
  hotkey: string;
  mode: TranscriptionMode;
  gpuBackend: GpuBackend;
  hasApiKey: boolean;
  lastResult: DictationCompletedPayload | null;
  completedSeq: number;
  error: string | null;
  onDismissError: () => void;
  onToggle: () => void;
  onGoToSettings: () => void;
}

export function DictationView({
  status,
  hotkey,
  mode,
  gpuBackend,
  hasApiKey,
  lastResult,
  completedSeq,
  error,
  onDismissError,
  onToggle,
  onGoToSettings,
}: DictationViewProps) {
  const [copied, setCopied] = useState(false);
  const [audioLevel, setAudioLevel] = useState(0);
  const stageRef = useRef<HTMLDivElement | null>(null);
  const rafRef = useRef<number | null>(null);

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

  useEffect(() => {
    return () => {
      if (rafRef.current !== null) {
        window.cancelAnimationFrame(rafRef.current);
      }
    };
  }, []);

  function handleOrbPointerMove(event: React.PointerEvent<HTMLDivElement>) {
    const el = stageRef.current;
    if (!el) return;
    const rect = el.getBoundingClientRect();
    const nx = (event.clientX - (rect.left + rect.width / 2)) / (rect.width / 2);
    const ny = (event.clientY - (rect.top + rect.height / 2)) / (rect.height / 2);
    const clampedX = Math.max(-1, Math.min(1, nx));
    const clampedY = Math.max(-1, Math.min(1, ny));
    const dist = Math.min(1, Math.hypot(clampedX, clampedY));
    const opacity = (1 - dist * 0.45) * 0.42;

    if (rafRef.current !== null) {
      window.cancelAnimationFrame(rafRef.current);
    }
    rafRef.current = window.requestAnimationFrame(() => {
      el.style.setProperty("--grain-x", `${(clampedX * 6).toFixed(2)}px`);
      el.style.setProperty("--grain-y", `${(clampedY * 6).toFixed(2)}px`);
      el.style.setProperty("--grain-opacity", opacity.toFixed(3));
      rafRef.current = null;
    });
  }

  function handleOrbPointerLeave() {
    const el = stageRef.current;
    if (!el) return;
    if (rafRef.current !== null) {
      window.cancelAnimationFrame(rafRef.current);
      rafRef.current = null;
    }
    el.style.setProperty("--grain-x", "0px");
    el.style.setProperty("--grain-y", "0px");
    el.style.setProperty("--grain-opacity", "0");
  }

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

  const modeTag =
    mode === "auto"
      ? "auto · live cloud → local"
      : mode === "cloud"
        ? "cloud · 0 mb vram"
        : `local · ${gpuBackend} gpu`;

  return (
    <div className="editorial-section hero-section">
      {error && <InfoBar severity="error" message={error} onDismiss={onDismissError} />}

      <div className="hero-grid">
        <div className="hero-left">
          <h1 className="editorial-headline">
            <span className="ink-strong">{STAGE_QUOTES.dictation.lead}</span>{" "}
            <span className="ink-muted">{STAGE_QUOTES.dictation.rest}</span>
          </h1>

          <div className="hero-cta-row">
            <button
              type="button"
              className={`cta-pill ${isListening ? "cta-pill-danger" : "cta-pill-primary"}`}
              onClick={onToggle}
              disabled={isTranscribing}
            >
              {isListening
                ? "stop & paste"
                : isTranscribing
                  ? "transcribing…"
                  : "start listening"}
            </button>

            <span className="mono-chip" title="global shortcut anywhere on windows">
              {formatHotkeyLabel(hotkey)}
            </span>
          </div>

          <div className="hero-quiet-meta">
            <button
              type="button"
              className={`tactile-chip chip-sm ${!hasApiKey && mode !== "local" ? "chip-sun" : ""}`}
              onClick={onGoToSettings}
              title="open settings to change engine mode or api key"
            >
              <span>
                {!hasApiKey && mode !== "local" ? "configure gemini key or local model" : modeTag}
              </span>
              <ArrowRightIcon size={12} />
            </button>
          </div>
        </div>

        <div className="hero-right">
          <div
            ref={stageRef}
            className="orb-stage"
            onPointerMove={handleOrbPointerMove}
            onPointerLeave={handleOrbPointerLeave}
          >
            <svg
              className="orb-micro-grain"
              viewBox="0 0 160 160"
              aria-hidden="true"
              focusable="false"
            >
              <defs>
                <pattern
                  id="kotha-orb-grain-dots"
                  width="8"
                  height="8"
                  patternUnits="userSpaceOnUse"
                >
                  <circle cx="1.5" cy="1.5" r="0.65" fill="currentColor" opacity="0.55" />
                  <circle cx="5.5" cy="4.5" r="0.55" fill="currentColor" opacity="0.4" />
                  <circle cx="3" cy="6.8" r="0.45" fill="currentColor" opacity="0.35" />
                </pattern>
                <radialGradient id="kotha-orb-grain-mask-grad" cx="50%" cy="50%" r="50%">
                  <stop offset="0%" stopColor="white" stopOpacity="1" />
                  <stop offset="68%" stopColor="white" stopOpacity="0.45" />
                  <stop offset="100%" stopColor="white" stopOpacity="0" />
                </radialGradient>
                <mask id="kotha-orb-grain-mask">
                  <rect width="160" height="160" fill="url(#kotha-orb-grain-mask-grad)" />
                </mask>
              </defs>
              <rect
                width="160"
                height="160"
                fill="url(#kotha-orb-grain-dots)"
                mask="url(#kotha-orb-grain-mask)"
              />
            </svg>

            <VoiceOrb
              status={status}
              audioLevel={audioLevel}
              size="hero"
              completedSeq={completedSeq}
              onClick={onToggle}
              disabled={isTranscribing}
            />
          </div>
        </div>
      </div>

      {lastResult && (
        <div className="wash-card transcript-card">
          <div className="wash-card-header">
            <div className="wash-card-meta">
              <span className="wash-card-title">last transcript</span>
              <span className="accent-tag tag-lilac">
                {lastResult.backend.toLowerCase()} · {lastResult.latencyMs} ms
              </span>
            </div>
            <button type="button" className="tactile-chip chip-sm" onClick={handleCopyLast}>
              {copied ? <CheckIcon size={13} /> : <CopyIcon size={13} />}
              <span>{copied ? "copied" : "copy"}</span>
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
