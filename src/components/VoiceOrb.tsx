import type { DictationStatus } from "../types";

interface VoiceOrbProps {
  status: DictationStatus;
  audioLevel?: number;
  size?: "hero" | "mini";
  completedSeq?: number;
  onClick?: () => void;
  disabled?: boolean;
}

const ORB_COPY: Record<DictationStatus, { ariaLabel: string; title: string; baseGlow: number }> = {
  idle: {
    ariaLabel: "start voice dictation",
    title: "click to start dictation",
    baseGlow: 0.16,
  },
  listening: {
    ariaLabel: "stop listening and paste transcript",
    title: "click to stop & paste",
    baseGlow: 0.42,
  },
  transcribing: {
    ariaLabel: "transcribing audio",
    title: "transcribing…",
    baseGlow: 0.28,
  },
};

export function VoiceOrb({
  status,
  audioLevel = 0,
  size = "hero",
  completedSeq = 0,
  onClick,
  disabled = false,
}: VoiceOrbProps) {
  const clamped = Math.min(1, Math.max(0, audioLevel));
  const copy = ORB_COPY[status];
  const scale = status === "listening" ? 1 + clamped * 0.14 : 1;
  const glowOpacity = status === "listening" ? copy.baseGlow + clamped * 0.52 : copy.baseGlow;
  const auroraOpacity = status === "listening" ? 0.5 + clamped * 0.5 : 0;
  const auroraScale = status === "listening" ? 1 + clamped * 0.08 : 0.96;

  const orbBody = (
    <span
      className={`voice-orb voice-orb-${size} is-${status}`}
      style={
        {
          "--orb-scale": scale.toFixed(3),
          "--orb-glow": glowOpacity.toFixed(3),
          "--orb-aurora": auroraOpacity.toFixed(3),
          "--orb-aurora-scale": auroraScale.toFixed(3),
        } as React.CSSProperties
      }
      aria-hidden={onClick ? undefined : true}
    >
      {size === "hero" && <span className="voice-orb-idle-ring" aria-hidden="true" />}
      <span className="voice-orb-halo" aria-hidden="true" />
      <span className="voice-orb-aurora" aria-hidden="true" />
      {status === "listening" && <span className="voice-orb-ripple" aria-hidden="true" />}
      {size === "hero" && completedSeq > 0 && (
        <span key={completedSeq} className="voice-orb-flyout" aria-hidden="true" />
      )}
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
