import type { EngineKind, GpuBackend, TranscriptionMode } from "./types";

export const DEFAULT_LOCAL_MODEL_ID = "large-v3-turbo-q5_0";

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

export interface BodyFontPreset {
  id: string;
  label: string;
  stack: string;
}

export const BODY_FONT_PRESETS: BodyFontPreset[] = [
  {
    id: "jakarta-siliguri",
    label: "jakarta + siliguri",
    stack: '"Plus Jakarta Sans", "Hind Siliguri", "Segoe UI Variable Text", "Segoe UI", "Nirmala UI", system-ui, sans-serif',
  },
  {
    id: "grotesk-siliguri",
    label: "space grotesk + siliguri",
    stack: '"Space Grotesk", "Hind Siliguri", "Segoe UI Variable Text", "Segoe UI", "Nirmala UI", system-ui, sans-serif',
  },
  {
    id: "outfit-anek",
    label: "outfit + anek bangla",
    stack: '"Outfit", "Anek Bangla", "Segoe UI Variable Text", "Segoe UI", "Nirmala UI", system-ui, sans-serif',
  },
  {
    id: "teknaf-oishee",
    label: "teknaf + alinur oishee",
    stack: '"TeknafRegular", "AlinurOishee", "Hind Siliguri", "Segoe UI", "Nirmala UI", system-ui, sans-serif',
  },
  {
    id: "nevera-oishee-b1",
    label: "nevera + oishee b1",
    stack: '"Nevera", "AlinurOisheeB1", "Hind Siliguri", "Segoe UI", "Nirmala UI", system-ui, sans-serif',
  },
  {
    id: "system",
    label: "system ui",
    stack: '"Segoe UI Variable Text", "Segoe UI", "Nirmala UI", system-ui, sans-serif',
  },
];

export function sanitizeCustomFontName(raw: string | null | undefined): string | null {
  if (!raw) return null;
  const cleaned = raw
    .replace(/[^A-Za-z0-9 _-]/g, "")
    .replace(/\s+/g, " ")
    .trim()
    .slice(0, 80);
  return cleaned.length > 0 ? cleaned : null;
}

export function resolveBodyFontStack(
  presetId: string,
  customFont: string | null | undefined,
): string {
  const preset =
    BODY_FONT_PRESETS.find((item) => item.id === presetId) ?? BODY_FONT_PRESETS[0];
  const custom = sanitizeCustomFontName(customFont);
  if (custom) {
    return `"${custom}", ${preset.stack}`;
  }
  return preset.stack;
}

export interface ShortcutKeyInput {
  code: string;
  ctrlKey: boolean;
  altKey: boolean;
  shiftKey: boolean;
  metaKey: boolean;
}

const CODE_TO_SHORTCUT_KEY: Record<string, string> = {
  Space: "Space",
  Tab: "Tab",
  Enter: "Enter",
  Backspace: "Backspace",
  Delete: "Delete",
  Insert: "Insert",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  ArrowUp: "Up",
  ArrowDown: "Down",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  Pause: "Pause",
  ScrollLock: "ScrollLock",
  PrintScreen: "PrintScreen",
  CapsLock: "CapsLock",
  Backquote: "Backquote",
  Minus: "Minus",
  Equal: "Equal",
  BracketLeft: "BracketLeft",
  BracketRight: "BracketRight",
  Backslash: "Backslash",
  Semicolon: "Semicolon",
  Quote: "Quote",
  Comma: "Comma",
  Period: "Period",
  Slash: "Slash",
};

/**
 * Convert a DOM KeyboardEvent-like payload into a canonical Kotha shortcut string
 * (e.g. `Ctrl+Alt+Space`, `F9`, `Ctrl+Shift+B`, `Alt+Numpad0`).
 * Returns `null` for standalone modifier presses, Escape, or unsupported keys.
 */
export function keyboardEventToShortcutString(input: ShortcutKeyInput): string | null {
  const { code, ctrlKey, altKey, shiftKey, metaKey } = input;
  if (
    !code ||
    code === "Escape" ||
    code === "ControlLeft" ||
    code === "ControlRight" ||
    code === "AltLeft" ||
    code === "AltRight" ||
    code === "ShiftLeft" ||
    code === "ShiftRight" ||
    code === "MetaLeft" ||
    code === "MetaRight"
  ) {
    return null;
  }

  let keyToken: string | null = null;
  if (/^Key[A-Z]$/.test(code)) {
    keyToken = code.slice(3);
  } else if (/^Digit[0-9]$/.test(code)) {
    keyToken = code.slice(5);
  } else if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) {
    keyToken = code;
  } else if (/^Numpad[0-9]$/.test(code)) {
    keyToken = code;
  } else if (Object.prototype.hasOwnProperty.call(CODE_TO_SHORTCUT_KEY, code)) {
    keyToken = CODE_TO_SHORTCUT_KEY[code];
  }

  if (!keyToken) return null;

  const parts: string[] = [];
  if (ctrlKey) parts.push("Ctrl");
  if (altKey) parts.push("Alt");
  if (shiftKey) parts.push("Shift");
  if (metaKey) parts.push("Super");
  parts.push(keyToken);
  return parts.join("+");
}
