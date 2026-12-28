import type { EngineKind, GpuBackend, TranscriptionMode } from "./types";

export interface InterimWordSplit {
  lead: string;
  tail: string;
  hasText: boolean;
}

export interface StageQuote {
  lead: string;
  rest: string;
}

export const STAGE_QUOTES: Record<"dictation" | "meetings" | "settings", StageQuote> = {
  dictation: {
    lead: "bol na, type hoye jabe.",
    rest: "bangla + english mix, straight where your cursor sits.",
  },
  meetings: {
    lead: "3-hour lecture or chaotic group call?",
    rest: "drop it, get clean notes & who said what.",
  },
  settings: {
    lead: "set it once, forget it.",
    rest: "flip a chip, keys stay locked in windows—zero bloat.",
  },
};

export interface ActiveEngineBadgeInput {
  mode: TranscriptionMode;
  gpuBackend: GpuBackend;
  hasApiKey: boolean;
  workerRunning: boolean;
  workerDevice: string | null;
  lastEngineKind: EngineKind | null;
}

/**
 * Split streaming interim text into a solid leading phrase and a softer trailing
 * 2-word tail so live বাংলা + english speech sharpens progressively as words settle.
 */
export function splitInterimWords(text: string): InterimWordSplit {
  const trimmed = text.trim();
  if (!trimmed) {
    return { lead: "", tail: "", hasText: false };
  }
  const words = trimmed.split(/\s+/);
  if (words.length <= 2) {
    return { lead: "", tail: words.join(" "), hasText: true };
  }
  return {
    lead: words.slice(0, -2).join(" "),
    tail: words.slice(-2).join(" "),
    hasText: true,
  };
}

/**
 * Deterministically resolve the compact engine badge ("cloud" | "vulkan" | "cuda" | "cpu")
 * displayed in the frameless top bar.
 */
export function resolveActiveEngineBadge(input: ActiveEngineBadgeInput): EngineKind {
  if (input.workerRunning && input.workerDevice) {
    const dev = input.workerDevice.toLowerCase();
    if (dev.includes("cuda")) return "cuda";
    if (dev.includes("cpu")) return "cpu";
    if (dev.includes("vulkan")) return "vulkan";
  }

  if (input.mode === "cloud") {
    return "cloud";
  }
  if (input.mode === "local") {
    return input.gpuBackend;
  }

  if (input.lastEngineKind) {
    return input.lastEngineKind;
  }
  return input.hasApiKey ? "cloud" : input.gpuBackend;
}

export function formatHotkeyLabel(hotkey: string): string {
  return hotkey
    .trim()
    .toLowerCase()
    .replace(/\s*\+\s*/g, " + ");
}

export function hasAsciiUppercase(text: string): boolean {
  return /[A-Z]/.test(text);
}
