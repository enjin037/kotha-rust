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

function parseWorkerDevice(workerDevice: string | null): EngineKind | null {
  if (!workerDevice) return null;
  const dev = workerDevice.toLowerCase();
  if (dev.includes("cuda")) return "cuda";
  if (dev.includes("cpu")) return "cpu";
  if (dev.includes("vulkan")) return "vulkan";
  return null;
}

/**
 * Deterministically resolve the compact engine badge ("cloud" | "vulkan" | "cuda" | "cpu")
 * displayed in the frameless top bar.
 */
export function resolveActiveEngineBadge(input: ActiveEngineBadgeInput): EngineKind {
  if (input.mode === "cloud") {
    return "cloud";
  }

  const warmDevice = input.workerRunning ? parseWorkerDevice(input.workerDevice) : null;

  if (input.mode === "local") {
    return warmDevice ?? input.gpuBackend;
  }

  if (input.lastEngineKind) {
    return input.lastEngineKind;
  }
  if (warmDevice) {
    return warmDevice;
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

export interface TranscriptTurn {
  index: number;
  timestamp: string | null;
  seconds: number | null;
  speaker: string | null;
  text: string;
  rawLine: string;
}

export interface ParsedTranscript {
  headerLines: string[];
  turns: TranscriptTurn[];
}

/**
 * Normalize an `MM:SS` or `HH:MM:SS` timestamp string (optionally bracketed) into `HH:MM:SS`.
 */
export function normalizeTimestamp(raw: string): string {
  const cleaned = raw.trim().replace(/^\[+/, "").replace(/\]+$/, "").trim();
  const parts = cleaned.split(":").map((part) => part.trim());
  if (parts.length === 2) {
    const m = Number.parseInt(parts[0], 10);
    const s = Number.parseInt(parts[1], 10);
    if (Number.isFinite(m) && Number.isFinite(s) && m >= 0 && s >= 0) {
      const total = m * 60 + s;
      const hh = Math.floor(total / 3600);
      const mm = Math.floor((total % 3600) / 60);
      const ss = total % 60;
      return `${String(hh).padStart(2, "0")}:${String(mm).padStart(2, "0")}:${String(ss).padStart(2, "0")}`;
    }
  } else if (parts.length === 3) {
    const h = Number.parseInt(parts[0], 10);
    const m = Number.parseInt(parts[1], 10);
    const s = Number.parseInt(parts[2], 10);
    if (Number.isFinite(h) && Number.isFinite(m) && Number.isFinite(s) && h >= 0 && m >= 0 && s >= 0) {
      const total = h * 3600 + m * 60 + s;
      const hh = Math.floor(total / 3600);
      const mm = Math.floor((total % 3600) / 60);
      const ss = total % 60;
      return `${String(hh).padStart(2, "0")}:${String(mm).padStart(2, "0")}:${String(ss).padStart(2, "0")}`;
    }
  }
  return cleaned;
}

export function timestampToSeconds(ts: string): number | null {
  const normalized = normalizeTimestamp(ts);
  const parts = normalized.split(":");
  if (parts.length !== 3) return null;
  const h = Number.parseInt(parts[0], 10);
  const m = Number.parseInt(parts[1], 10);
  const s = Number.parseInt(parts[2], 10);
  if (!Number.isFinite(h) || !Number.isFinite(m) || !Number.isFinite(s)) return null;
  return h * 3600 + m * 60 + s;
}

/**
 * Parse a Kotha Meeting Session Markdown transcript into compact header metadata and
 * structured clickable turns so timestamped jumps can scroll directly to the matching line.
 */
export function parseTranscriptMarkdown(markdown: string): ParsedTranscript {
  const headerLines: string[] = [];
  const turns: TranscriptTurn[] = [];
  let passedSeparator = false;

  for (const rawLine of markdown.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (!trimmed) continue;

    if (trimmed === "---") {
      passedSeparator = true;
      continue;
    }

    if (!passedSeparator && (trimmed.startsWith("#") || trimmed.startsWith("- **"))) {
      headerLines.push(trimmed);
      continue;
    }

    // Match **[HH:MM:SS] SPEAKER_XX:** text
    const boldWithSpeaker = trimmed.match(/^\*\*\[(\d{1,2}:\d{2}(?::\d{2})?)\]\s+([^:*]+?):?\*\*:?\s*(.+)$/);
    if (boldWithSpeaker) {
      const ts = normalizeTimestamp(boldWithSpeaker[1]);
      turns.push({
        index: turns.length,
        timestamp: ts,
        seconds: timestampToSeconds(ts),
        speaker: boldWithSpeaker[2].trim(),
        text: boldWithSpeaker[3].trim(),
        rawLine,
      });
      continue;
    }

    // Match **[HH:MM:SS]** text
    const boldNoSpeaker = trimmed.match(/^\*\*\[(\d{1,2}:\d{2}(?::\d{2})?)\]\*\*:?\s*(.+)$/);
    if (boldNoSpeaker) {
      const ts = normalizeTimestamp(boldNoSpeaker[1]);
      turns.push({
        index: turns.length,
        timestamp: ts,
        seconds: timestampToSeconds(ts),
        speaker: null,
        text: boldNoSpeaker[2].trim(),
        rawLine,
      });
      continue;
    }

    // Match plain [HH:MM:SS] Speaker: text or [HH:MM:SS] text
    const plainMatch = trimmed.match(/^\[(\d{1,2}:\d{2}(?::\d{2})?)\]\s*(?:[-–—]\s*)?(?:([^:]{1,32}):\s+)?(.+)$/);
    if (plainMatch) {
      const ts = normalizeTimestamp(plainMatch[1]);
      turns.push({
        index: turns.length,
        timestamp: ts,
        seconds: timestampToSeconds(ts),
        speaker: plainMatch[2]?.trim() || null,
        text: plainMatch[3].trim(),
        rawLine,
      });
      continue;
    }

    turns.push({
      index: turns.length,
      timestamp: null,
      seconds: null,
      speaker: null,
      text: trimmed,
      rawLine,
    });
  }

  return { headerLines, turns };
}

/**
 * Locate the turn index matching a target timestamp (exact normalized match first,
 * falling back to the nearest timestamped turn in seconds).
 */
export function findMatchingTurnIndex(turns: TranscriptTurn[], targetTimestamp: string): number {
  if (turns.length === 0) return -1;
  const normalized = normalizeTimestamp(targetTimestamp);
  const exact = turns.findIndex((t) => t.timestamp === normalized);
  if (exact >= 0) return exact;

  const targetSec = timestampToSeconds(normalized);
  if (targetSec === null) return -1;

  let bestIdx = -1;
  let bestDiff = Number.POSITIVE_INFINITY;
  for (let i = 0; i < turns.length; i += 1) {
    const sec = turns[i].seconds;
    if (sec === null) continue;
    const diff = Math.abs(sec - targetSec);
    if (diff < bestDiff) {
      bestDiff = diff;
      bestIdx = i;
    }
  }
  return bestIdx;
}

export function formatFileSizeLabel(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 b";
  if (bytes < 1024) return `${Math.round(bytes)} b`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} kb`;
  if (bytes < 1024 * 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} mb`;
  return `${(bytes / (1024 * 1024 * 1024)).toFixed(2)} gb`;
}

export function formatDurationSec(seconds: number): string {
  const clamped = Number.isFinite(seconds) && seconds > 0 ? Math.round(seconds) : 0;
  const hh = Math.floor(clamped / 3600);
  const mm = Math.floor((clamped % 3600) / 60);
  const ss = clamped % 60;
  return `${String(hh).padStart(2, "0")}:${String(mm).padStart(2, "0")}:${String(ss).padStart(2, "0")}`;
}
