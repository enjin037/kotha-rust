import type { DictationStatus } from "../types";

interface VoiceOrbProps {
  status: DictationStatus;
  audioLevel?: number;
  size?: "hero" | "mini";
  onClick?: () => void;
  disabled?: boolean;
}

const ORB_COPY: Record<DictationStatus, { ariaLabel: string; title: string; baseGlow: number }> = {
  idle: {
    ariaLabel: "Start voice dictation",
    title: "Click to start dictation",
    baseGlow: 0.22,
  },
  listening: {
    ariaLabel: "Stop listening and paste transcript",
    title: "Click to stop & paste",
    baseGlow: 0.35,
  },
  transcribing: {
    ariaLabel: "Transcribing audio",
    title: "Transcribing…",
    baseGlow: 0.55,
  },
};

export function VoiceOrb({
  status,
  audioLevel = 0,
  size = "hero",
  onClick,
  disabled = false,
}: VoiceOrbProps) {
  const clamped = Math.min(1, Math.max(0, audioLevel));
  const copy = ORB_COPY[status];
  const scale = status === "listening" ? 1 + clamped * 0.14 : 1;
  const glowOpacity = status === "listening" ? copy.baseGlow + clamped * 0.65 : copy.baseGlow;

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
      {status === "listening" && <span className="voice-orb-ripple" />}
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
      aria-label={copy.ariaLabel}
      title={copy.title}
    >
      {orbBody}
    </button>
  );
}
