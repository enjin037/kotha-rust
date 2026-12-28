import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { subscribeSystemAndStorageTheme } from "../theme";
import type {
  DictationAudioLevelPayload,
  DictationEventPayload,
  DictationInterimPayload,
  DictationStatus,
} from "../types";
import { splitInterimWords } from "../utils";
import { VoiceOrb } from "./VoiceOrb";

const BAR_WEIGHTS = [0.42, 0.72, 0.96, 1.0, 0.86, 0.62, 0.38];

export function HudWindow() {
  const [status, setStatus] = useState<DictationStatus>("idle");
  const [level, setLevel] = useState<number>(0);
  const [interimText, setInterimText] = useState<string>("");
  const [tick, setTick] = useState<number>(0);

  useEffect(() => subscribeSystemAndStorageTheme(() => {}), []);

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
  const interim = splitInterimWords(interimText);
  const hasInterim = isListening && interim.hasText;

  return (
    <div className="hud-stage">
      <div
        className={`hud-pill ${isListening ? "hud-listening" : "hud-transcribing"} ${
          hasInterim ? "hud-expanded" : ""
        }`}
      >
        <div className="hud-main-row">
          <VoiceOrb status={status} audioLevel={level} size="mini" />

          {isListening ? (
            <>
              <div className="hud-wave" aria-label="Live microphone waveform">
                {BAR_WEIGHTS.map((weight, idx) => {
                  const phase = Math.sin(tick * 0.55 + idx * 0.9) * 0.18 + 0.82;
                  const normalized = Math.min(1, Math.max(0.1, level * weight * phase));
                  const heightPx = Math.round(4 + normalized * 16);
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
            <span className="hud-label">Transcribing…</span>
          )}
        </div>

        {hasInterim && (
          <div className="hud-interim-text" lang="bn">
            {interim.lead && <span className="hud-interim-solid">{interim.lead} </span>}
            <span className="hud-interim-soft">{interim.tail}</span>
          </div>
        )}
      </div>
    </div>
  );
}
