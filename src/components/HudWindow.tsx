import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type {
  DictationAudioLevelPayload,
  DictationEventPayload,
  DictationInterimPayload,
  DictationStatus,
} from "../types";

const BAR_WEIGHTS = [0.38, 0.62, 0.86, 1.0, 0.92, 0.78, 0.56, 0.42, 0.3];

export function HudWindow() {
  const [status, setStatus] = useState<DictationStatus>("idle");
  const [level, setLevel] = useState<number>(0);
  const [interimText, setInterimText] = useState<string>("");
  const [tick, setTick] = useState<number>(0);

  useEffect(() => {
    const unlisteners: Array<() => void> = [];

    async function setup() {
      const initial = await invoke<DictationStatus>("get_dictation_state").catch(
        () => "idle" as DictationStatus,
      );
      setStatus(initial);

      unlisteners.push(
        await listen<DictationEventPayload>("dictation-state-changed", (event) => {
          const next = event.payload.status;
          setStatus(next);
          if (next === "idle") {
            setInterimText("");
            setLevel(0);
          } else if (next === "listening") {
            setInterimText("");
          }
        }),
        await listen<DictationInterimPayload>("dictation-interim", (event) => {
          setInterimText(event.payload.text);
        }),
        await listen<DictationAudioLevelPayload>("dictation-audio-level", (event) => {
          setLevel(event.payload.level);
          setTick((t) => (t + 1) % 60);
        }),
      );
    }

    setup();
    return () => {
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  }, []);

  if (status === "idle") {
    return null;
  }

  const isListening = status === "listening";
  const hasInterim = isListening && interimText.trim().length > 0;

  return (
    <div className="hud-stage">
      <div
        className={`hud-pill ${isListening ? "hud-listening" : "hud-transcribing"} ${
          hasInterim ? "hud-expanded" : ""
        }`}
      >
        <div className="hud-main-row">
          {isListening ? (
            <>
              <span className="hud-rec-dot" aria-hidden="true" />
              <div className="hud-wave" aria-label="Live microphone waveform">
                {BAR_WEIGHTS.map((weight, idx) => {
                  const phase = Math.sin((tick * 0.55) + idx * 0.85) * 0.16 + 0.84;
                  const normalized = Math.min(1, Math.max(0.08, level * weight * phase));
                  const heightPx = Math.round(4 + normalized * 18);
                  return (
                    <span
                      key={idx}
                      className="hud-wave-bar"
                      style={{ height: `${heightPx}px` }}
                    />
                  );
                })}
              </div>
              {!hasInterim && <span className="hud-label">Listening</span>}
            </>
          ) : (
            <>
              <span className="hud-spinner" aria-hidden="true" />
              <span className="hud-label">Transcribing…</span>
            </>
          )}
        </div>

        {hasInterim && (
          <div className="hud-interim-text" lang="bn">
            {interimText}
          </div>
        )}
      </div>
    </div>
  );
}
