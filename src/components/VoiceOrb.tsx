import type { DictationStatus } from "../types";

interface VoiceOrbProps {
  status: DictationStatus;
  audioLevel?: number;
  size?: "hero" | "mini";
  onClick?: () => void;
  disabled?: boolean;
}

export function VoiceOrb({
  status,
  audioLevel = 0,
  size = "hero",
  onClick,
  disabled = false,
}: VoiceOrbProps) {
  const clamped = Math.min(1, Math.max(0, audioLevel));
  const scale = status === "listening" ? 1 + clamped * 0.14 : 1;
  const glowOpacity = status === "listening" ? 0.35 + clamped * 0.65 : status === "transcribing" ? 0.55 : 0.22;

  const orbBody = (
    <span
      className={`voice-orb voice-orb-${size} is-${status}`}
      style={
        {
          "--orb-scale": scale.toFixed(3),
          "--orb-glow": glowOpacity.toFixed(3),
        } as React.CSSProperties
      }
      aria-hidden={onClick ? undefined : true}
    >
      <span className="voice-orb-halo" />
      <span className="voice-orb-sphere">
        <span className="voice-orb-liquid" />
        <span className="voice-orb-specular" />
        <span className="voice-orb-rim" />
      </span>
    </span>
  );

  if (!onClick) {
    return orbBody;
  }

  return (
    <button
      type="button"
      className="voice-orb-btn"
      onClick={onClick}
      disabled={disabled}
      aria-label={
        status === "listening"
          ? "Stop listening and paste transcript"
          : status === "transcribing"
            ? "Transcribing audio"
            : "Start voice dictation"
      }
      title={
        status === "listening"
          ? "Click to stop & paste"
          : status === "transcribing"
            ? "Transcribing…"
            : "Click to start dictation"
      }
    >
      {orbBody}
    </button>
  );
}
