import test from "node:test";
import assert from "node:assert/strict";
import {
  STAGE_QUOTES,
  formatHotkeyLabel,
  hasAsciiUppercase,
  resolveActiveEngineBadge,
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
