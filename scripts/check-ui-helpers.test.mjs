import test from "node:test";
import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
  BODY_FONT_PRESETS,
  STAGE_QUOTES,
  findMatchingTurnIndex,
  formatDurationSec,
  formatFileSizeLabel,
  formatHotkeyLabel,
  hasAsciiUppercase,
  keyboardEventToShortcutString,
  normalizeTimestamp,
  resolveActiveEngineBadge,
  resolveBodyFontStack,
  sanitizeCustomFontName,
  splitInterimWords,
} from "../src/utils.ts";

test("splitInterimWords handles empty and whitespace-only input", () => {
  assert.deepEqual(splitInterimWords(""), { lead: "", tail: "", hasText: false });
  assert.deepEqual(splitInterimWords("   \t\n  "), { lead: "", tail: "", hasText: false });
});

test("splitInterimWords keeps 1-2 words entirely in the ghost tail", () => {
  assert.deepEqual(splitInterimWords("হ্যালো"), {
    lead: "",
    tail: "হ্যালো",
    hasText: true,
  });
  assert.deepEqual(splitInterimWords("আসসালামু আলাইকুম"), {
    lead: "",
    tail: "আসসালামু আলাইকুম",
    hasText: true,
  });
});

test("splitInterimWords locks settled leading words and ghosts the trailing 2 words", () => {
  assert.deepEqual(splitInterimWords("আজকে  deploy   korbo   production এ"), {
    lead: "আজকে deploy korbo",
    tail: "production এ",
    hasText: true,
  });
});

test("resolveActiveEngineBadge derives cloud, vulkan, cuda, and cpu deterministically", () => {
  assert.equal(
    resolveActiveEngineBadge({
      mode: "cloud",
      gpuBackend: "vulkan",
      hasApiKey: true,
      workerRunning: false,
      workerDevice: null,
      lastEngineKind: null,
    }),
    "cloud",
  );

  assert.equal(
    resolveActiveEngineBadge({
      mode: "local",
      gpuBackend: "cuda",
      hasApiKey: true,
      workerRunning: false,
      workerDevice: null,
      lastEngineKind: null,
    }),
    "cuda",
  );

  assert.equal(
    resolveActiveEngineBadge({
      mode: "auto",
      gpuBackend: "vulkan",
      hasApiKey: true,
      workerRunning: false,
      workerDevice: null,
      lastEngineKind: null,
    }),
    "cloud",
  );

  assert.equal(
    resolveActiveEngineBadge({
      mode: "auto",
      gpuBackend: "vulkan",
      hasApiKey: false,
      workerRunning: false,
      workerDevice: null,
      lastEngineKind: null,
    }),
    "vulkan",
  );

  assert.equal(
    resolveActiveEngineBadge({
      mode: "auto",
      gpuBackend: "vulkan",
      hasApiKey: true,
      workerRunning: false,
      workerDevice: null,
      lastEngineKind: "vulkan",
    }),
    "vulkan",
  );

  assert.equal(
    resolveActiveEngineBadge({
      mode: "local",
      gpuBackend: "vulkan",
      hasApiKey: false,
      workerRunning: true,
      workerDevice: "cpu",
      lastEngineKind: null,
    }),
    "cpu",
  );

  assert.equal(
    resolveActiveEngineBadge({
      mode: "local",
      gpuBackend: "cuda",
      hasApiKey: false,
      workerRunning: true,
      workerDevice: "cuda · llama",
      lastEngineKind: null,
    }),
    "cuda",
  );

  // Cloud mode ALWAYS reports "cloud", even if a local worker is still warm in its idle window.
  assert.equal(
    resolveActiveEngineBadge({
      mode: "cloud",
      gpuBackend: "vulkan",
      hasApiKey: true,
      workerRunning: true,
      workerDevice: "vulkan · llama",
      lastEngineKind: "vulkan",
    }),
    "cloud",
  );

  // Auto mode prefers lastEngineKind ("cloud") over a still-warm local worker.
  assert.equal(
    resolveActiveEngineBadge({
      mode: "auto",
      gpuBackend: "vulkan",
      hasApiKey: true,
      workerRunning: true,
      workerDevice: "vulkan",
      lastEngineKind: "cloud",
    }),
    "cloud",
  );

  // Auto mode with no lastEngineKind falls back to the warm worker device before default cloud.
  assert.equal(
    resolveActiveEngineBadge({
      mode: "auto",
      gpuBackend: "vulkan",
      hasApiKey: true,
      workerRunning: true,
      workerDevice: "cuda · llama",
      lastEngineKind: null,
    }),
    "cuda",
  );

  // Selected TinyASR CPU model reports "cpu" in local/keyless-auto mode even before worker warm-up.
  assert.equal(
    resolveActiveEngineBadge({
      mode: "local",
      gpuBackend: "vulkan",
      selectedModelEngine: "tinyAsr",
      hasApiKey: false,
      workerRunning: false,
      workerDevice: null,
      lastEngineKind: null,
    }),
    "cpu",
  );
  assert.equal(
    resolveActiveEngineBadge({
      mode: "auto",
      gpuBackend: "vulkan",
      selectedModelEngine: "tinyAsr",
      hasApiKey: false,
      workerRunning: false,
      workerDevice: null,
      lastEngineKind: null,
    }),
    "cpu",
  );
});

test("formatHotkeyLabel normalizes Windows shortcut strings to spaced lowercase", () => {
  assert.equal(formatHotkeyLabel("Ctrl+Alt+Space"), "ctrl + alt + space");
  assert.equal(formatHotkeyLabel("  Win+Shift+K "), "win + shift + k");
});

test("stage quotes match v0.5.0 spec verbatim and contain zero ASCII uppercase letters", () => {
  assert.equal(
    `${STAGE_QUOTES.dictation.lead} ${STAGE_QUOTES.dictation.rest}`,
    "bol na, type hoye jabe. bangla + english mix, straight where your cursor sits.",
  );
  assert.equal(
    `${STAGE_QUOTES.meetings.lead} ${STAGE_QUOTES.meetings.rest}`,
    "3-hour lecture or chaotic group call? drop it, get clean notes & who said what.",
  );
  assert.equal(
    `${STAGE_QUOTES.settings.lead} ${STAGE_QUOTES.settings.rest}`,
    "set it once, forget it. flip a chip, keys stay locked in windows—zero bloat.",
  );

  for (const quote of Object.values(STAGE_QUOTES)) {
    assert.equal(hasAsciiUppercase(quote.lead), false);
    assert.equal(hasAsciiUppercase(quote.rest), false);
  }
});

test("normalizeTimestamp canonicalizes mm:ss and hh:mm:ss timestamps", () => {
  assert.equal(normalizeTimestamp("[01:05]"), "00:01:05");
  assert.equal(normalizeTimestamp("1:2:3"), "01:02:03");
  assert.equal(normalizeTimestamp("00:12:34"), "00:12:34");
  assert.equal(normalizeTimestamp("  [12:34] "), "00:12:34");
});

test("findMatchingTurnIndex matches structured Meeting Session turns by exact or nearest timestamp", () => {
  const turns = [
    {
      index: 0,
      timestamp: "00:00:05",
      seconds: 5,
      speaker: "SPEAKER_00",
      text: "আসসালামু আলাইকুম, sprint review শুরু করি।",
    },
    {
      index: 1,
      timestamp: "00:01:15",
      seconds: 75,
      speaker: "SPEAKER_01",
      text: "api migration আমরা friday এর মধ্যে deploy করবো।",
    },
    {
      index: 2,
      timestamp: "00:03:00",
      seconds: 180,
      speaker: null,
      text: "closing summary note without speaker.",
    },
  ];

  assert.equal(findMatchingTurnIndex(turns, "00:01:15"), 1);
  assert.equal(findMatchingTurnIndex(turns, "01:15"), 1);
  assert.equal(findMatchingTurnIndex(turns, "00:01:18"), 1);
  assert.equal(findMatchingTurnIndex(turns, "00:02:55"), 2);
  assert.equal(findMatchingTurnIndex([], "00:01:00"), -1);
});

test("formatFileSizeLabel formats byte counts in strictly lowercase units", () => {
  assert.equal(formatFileSizeLabel(512), "512 b");
  assert.equal(formatFileSizeLabel(4096), "4 kb");
  assert.equal(formatFileSizeLabel(15_728_640), "15.0 mb");
  assert.equal(formatFileSizeLabel(1_610_612_736), "1.50 gb");
  assert.equal(hasAsciiUppercase(formatFileSizeLabel(15_728_640)), false);
});

test("formatDurationSec formats seconds into hh:mm:ss", () => {
  assert.equal(formatDurationSec(0), "00:00:00");
  assert.equal(formatDurationSec(65.2), "00:01:05");
  assert.equal(formatDurationSec(6130), "01:42:10");
});

test("App.css preserves logo, hero headline, and dock stage fonts while using modern readable body fonts", () => {
  const dir = path.dirname(fileURLToPath(import.meta.url));
  const css = fs.readFileSync(path.join(dir, "..", "src", "App.css"), "utf8");

  assert.match(css, /--font-brand-en:\s*"Nevera"/);
  assert.match(css, /--font-brand-bn:\s*"AlinurOishee"/);
  assert.match(css, /--font-display:\s*"TeknafRegular"/);
  assert.match(css, /--font-sans:\s*"Plus Jakarta Sans",\s*"Hind Siliguri"/);

  const fontSansLine = css.match(/--font-sans:[^;]+;/)?.[0] ?? "";
  assert.equal(fontSansLine.includes("TeknafRegular"), false);
  assert.equal(fontSansLine.includes("AlinurOishee"), false);

  assert.match(css, /\.dock-pill\s*\{[^}]*font-family:\s*var\(--font-display\)/s);
  assert.match(css, /\.editorial-headline\s*\{[^}]*font-family:\s*var\(--font-display\)/s);
  assert.match(css, /\.editorial-subhead\s*\{[^}]*font-family:\s*var\(--font-display\)/s);
  assert.match(css, /\.dock-brand-en\s*\{[^}]*font-family:\s*var\(--font-brand-en\)/s);
  assert.match(css, /\.dock-brand-bn\s*\{[^}]*font-family:\s*var\(--font-brand-bn\)/s);
  assert.match(css, /font-family:\s*"Space Grotesk"/);
  assert.match(css, /font-family:\s*"Outfit"/);
  assert.match(css, /font-family:\s*"Anek Bangla"/);
  assert.match(css, /font-family:\s*"AlinurOisheeB1"/);
});

test("body font presets cover all 6 v0.6.0 options and sanitize custom font names against CSS injection", () => {
  assert.equal(BODY_FONT_PRESETS.length, 6);
  const ids = BODY_FONT_PRESETS.map((p) => p.id);
  assert.deepEqual(ids, [
    "jakarta-siliguri",
    "grotesk-siliguri",
    "outfit-anek",
    "teknaf-oishee",
    "nevera-oishee-b1",
    "system",
  ]);

  assert.equal(sanitizeCustomFontName("  Inter  "), "Inter");
  assert.equal(sanitizeCustomFontName('Inter"; background:red; /*'), "Inter backgroundred");
  assert.equal(sanitizeCustomFontName("   "), null);
  assert.equal(sanitizeCustomFontName(null), null);

  const defaultStack = resolveBodyFontStack("jakarta-siliguri", null);
  assert.match(defaultStack, /^"Plus Jakarta Sans", "Hind Siliguri"/);

  const neveraStack = resolveBodyFontStack("nevera-oishee-b1", null);
  assert.match(neveraStack, /^"Nevera", "AlinurOisheeB1"/);

  const customStack = resolveBodyFontStack("outfit-anek", "JetBrains Mono");
  assert.match(customStack, /^"JetBrains Mono", "Outfit", "Anek Bangla"/);

  const unknownFallback = resolveBodyFontStack("nonexistent", null);
  assert.equal(unknownFallback, defaultStack);
});

test("keyboardEventToShortcutString maps single keys, modifiers, function keys, and numpad cleanly", () => {
  assert.equal(
    keyboardEventToShortcutString({ code: "Space", ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }),
    "Ctrl+Alt+Space",
  );
  assert.equal(
    keyboardEventToShortcutString({ code: "F9", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false }),
    "F9",
  );
  assert.equal(
    keyboardEventToShortcutString({ code: "F15", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false }),
    "F15",
  );
  assert.equal(
    keyboardEventToShortcutString({ code: "KeyB", ctrlKey: true, altKey: false, shiftKey: true, metaKey: false }),
    "Ctrl+Shift+B",
  );
  assert.equal(
    keyboardEventToShortcutString({ code: "Digit4", ctrlKey: true, altKey: true, shiftKey: false, metaKey: false }),
    "Ctrl+Alt+4",
  );
  assert.equal(
    keyboardEventToShortcutString({ code: "Pause", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false }),
    "Pause",
  );
  assert.equal(
    keyboardEventToShortcutString({ code: "Numpad0", ctrlKey: false, altKey: true, shiftKey: false, metaKey: false }),
    "Alt+Numpad0",
  );
  assert.equal(
    keyboardEventToShortcutString({ code: "ArrowUp", ctrlKey: true, altKey: false, shiftKey: false, metaKey: false }),
    "Ctrl+Up",
  );
  // Standalone modifier keys and Escape are ignored / cancel recording
  assert.equal(
    keyboardEventToShortcutString({ code: "ControlLeft", ctrlKey: true, altKey: false, shiftKey: false, metaKey: false }),
    null,
  );
  assert.equal(
    keyboardEventToShortcutString({ code: "Escape", ctrlKey: false, altKey: false, shiftKey: false, metaKey: false }),
    null,
  );
});
