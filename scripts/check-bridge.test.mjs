import test from "node:test";
import assert from "node:assert/strict";
import { DEFAULT_SETTINGS, InMemoryTransport, KothaBridge } from "../src/bridge.ts";

function makeBaseTransport(overrides = {}) {
  const settings = overrides.settings ?? { ...DEFAULT_SETTINGS };
  const models = overrides.models ?? [
    {
      id: "model-a",
      name: "Model A",
      filename: "a.bin",
      sizeLabel: "500 MB",
      description: "desc",
      downloadUrl: "https://example.com/a.bin",
      role: "codeSwitch",
      engine: "whisper",
      supportsTimestamps: true,
      recommended: true,
      installed: true,
      fileSizeBytes: 500,
    },
  ];
  const vocabPacks = overrides.vocabPacks ?? [
    { id: "tech_dev", label: "tech / dev", count: 20, hint: "react, rust, কোড" },
  ];
  const worker = overrides.worker ?? { running: false, device: null, modelPath: null };

  const transport = new InMemoryTransport()
    .handle("get_dictation_state", () => overrides.status ?? "idle")
    .handle("get_settings", () => settings)
    .handle("has_api_key", () => overrides.hasApiKey ?? true)
    .handle("list_models", () => models)
    .handle("list_vocab_packs", () => vocabPacks)
    .handle("get_worker_status", () => worker)
    .handle("get_diarization_status", () => {
      if (overrides.failDiarization) throw new Error("diarization unavailable");
      return { installed: true, sizeLabel: "32 mb" };
    })
    .handle("list_input_devices", () => {
      if (overrides.failDevices) throw new Error("no mic");
      return ["Default Mic", "USB Headset"];
    });

  return transport;
}

test("KothaBridge hydrates state and keeps high-frequency audio level events leaf-scoped", async () => {
  const transport = makeBaseTransport({ failDiarization: true, failDevices: true });
  const bridge = new KothaBridge(transport);

  await bridge.hydrate();
  const snap = bridge.getSnapshot();

  assert.equal(snap.hydrated, true);
  assert.equal(snap.bootError, null);
  assert.equal(snap.status, "idle");
  assert.equal(snap.hasApiKey, true);
  assert.equal(snap.vocabPacks.length, 1);
  assert.equal(snap.vocabPacks[0].id, "tech_dev");
  assert.equal(snap.diarStatus, null);
  assert.deepEqual(snap.inputDevices, []);
  assert.equal(snap.activeEngine, "cloud");
  assert.equal(snap.vramStatusLabel, "0 mb vram · idle");

  // Strict CODING_STANDARDS.md invariant: 20 Hz RMS levels stay leaf-scoped to DictationView / HudWindow.
  const events = transport.listenedEvents();
  assert.equal(events.includes("dictation-audio-level"), false);
  assert.equal(events.includes("dictation-interim"), false);
  assert.equal(events.includes("settings-changed"), true);
  assert.equal(events.includes("meeting-progress"), true);

  bridge.dispose();
  assert.equal(transport.listenerCount(), 0);
});

test("KothaBridge refreshes models and worker status only when gpuBackend changes", async () => {
  let currentSettings = { ...DEFAULT_SETTINGS, mode: "local", gpuBackend: "vulkan" };
  let modelListCalls = 0;
  let workerStatusCalls = 0;

  const transport = makeBaseTransport({ settings: currentSettings })
    .handle("list_models", () => {
      modelListCalls += 1;
      return [{ id: `m-${modelListCalls}`, name: "M", filename: "m.bin", sizeLabel: "1 gb", description: "", downloadUrl: "", role: "codeSwitch", engine: "whisper", supportsTimestamps: true, recommended: false, installed: false, fileSizeBytes: null }];
    })
    .handle("get_worker_status", () => {
      workerStatusCalls += 1;
      return {
        running: currentSettings.gpuBackend === "cuda",
        device: currentSettings.gpuBackend === "cuda" ? "cuda" : null,
        modelPath: null,
      };
    })
    .handle("save_settings", (args) => {
      currentSettings = args.newSettings;
      return currentSettings;
    });

  const bridge = new KothaBridge(transport);
  await bridge.hydrate();
  const baseModelCalls = modelListCalls;
  const baseWorkerCalls = workerStatusCalls;

  // Non-backend setting change must not trigger model/worker refreshes.
  await bridge.saveSettings({ ...currentSettings, autoPaste: false });
  assert.equal(modelListCalls, baseModelCalls);
  assert.equal(workerStatusCalls, baseWorkerCalls);

  // GPU backend switch resets lastEngineKind and refreshes both models and worker status.
  transport.emit("dictation-completed", {
    text: "হ্যালো",
    backend: "vulkan",
    latencyMs: 120,
    engineKind: "vulkan",
    fallbackUsed: false,
  });
  await Promise.resolve();
  assert.equal(bridge.getSnapshot().lastEngineKind, "vulkan");

  const afterDictationWorkerCalls = workerStatusCalls;
  await bridge.saveSettings({ ...currentSettings, gpuBackend: "cuda" });
  assert.equal(bridge.getSnapshot().settings.gpuBackend, "cuda");
  assert.equal(bridge.getSnapshot().lastEngineKind, null);
  assert.equal(modelListCalls, baseModelCalls + 1);
  assert.equal(workerStatusCalls, afterDictationWorkerCalls + 1);
  assert.equal(bridge.getSnapshot().activeEngine, "cuda");

  // External settings-changed with backend switch also refreshes models & worker status.
  const preEventModelCalls = modelListCalls;
  currentSettings = { ...currentSettings, gpuBackend: "vulkan" };
  transport.emit("settings-changed", currentSettings);
  await new Promise((resolve) => setTimeout(resolve, 10));
  assert.equal(modelListCalls, preEventModelCalls + 1);
  assert.equal(bridge.getSnapshot().settings.gpuBackend, "vulkan");

  // Synchronous settings-changed emitted inside save_settings must NOT trigger a duplicate refresh.
  const syncEventModelCalls = modelListCalls;
  transport.handle("save_settings", (args) => {
    currentSettings = args.newSettings;
    transport.emit("settings-changed", currentSettings);
    return currentSettings;
  });
  await bridge.saveSettings({ ...currentSettings, gpuBackend: "cuda" });
  assert.equal(modelListCalls, syncEventModelCalls + 1);
  assert.equal(bridge.getSnapshot().settings.gpuBackend, "cuda");

  bridge.dispose();
});

test("KothaBridge flashes fallback badge on fallbackUsed, bumps seq on repeats, and clears after timeout", async () => {
  const transport = makeBaseTransport();
  const bridge = new KothaBridge(transport, { fallbackFlashMs: 25 });
  await bridge.hydrate();

  transport.emit("dictation-completed", {
    text: "test output",
    backend: "local",
    latencyMs: 200,
    engineKind: "vulkan",
    fallbackUsed: false,
  });
  assert.equal(bridge.getSnapshot().engineFallbackFlashing, false);
  assert.equal(bridge.getSnapshot().fallbackFlashSeq, 0);
  assert.equal(bridge.getSnapshot().completedSeq, 1);

  transport.emit("dictation-completed", {
    text: "fallback output 1",
    backend: "local",
    latencyMs: 450,
    engineKind: "cpu",
    fallbackUsed: true,
  });
  assert.equal(bridge.getSnapshot().engineFallbackFlashing, true);
  assert.equal(bridge.getSnapshot().fallbackFlashSeq, 1);
  assert.equal(bridge.getSnapshot().completedSeq, 2);
  assert.equal(bridge.getSnapshot().lastEngineKind, "cpu");

  // Consecutive fallback bumps fallbackFlashSeq so the 1-shot CSS flash replays.
  transport.emit("dictation-completed", {
    text: "fallback output 2",
    backend: "local",
    latencyMs: 390,
    engineKind: "cpu",
    fallbackUsed: true,
  });
  assert.equal(bridge.getSnapshot().engineFallbackFlashing, true);
  assert.equal(bridge.getSnapshot().fallbackFlashSeq, 2);

  await new Promise((resolve) => setTimeout(resolve, 50));
  assert.equal(bridge.getSnapshot().engineFallbackFlashing, false);

  bridge.dispose();
});

test("KothaBridge cancels superseded and explicitly cancelled meeting audio probes", async () => {
  const pending = [];
  const transport = makeBaseTransport().handle("probe_meeting_audio", (args) => {
    return new Promise((resolve, reject) => {
      pending.push({ args, resolve, reject });
    });
  });
  const bridge = new KothaBridge(transport);
  await bridge.hydrate();

  const first = bridge.probeMeetingAudio("a.m4a", false, true);
  const second = bridge.probeMeetingAudio("b.m4a", false, true);

  pending[1].resolve({
    durationSec: 120,
    durationLabel: "00:02:00",
    fileSizeBytes: 2048,
    estimatedVramMb: 950,
    vramLabel: "~950 mb vram · cuda",
  });
  // Even if the superseded probe later rejects, it must report cancelled instead of throwing.
  pending[0].reject(new Error("stale probe failure"));

  const [firstOutcome, secondOutcome] = await Promise.all([first, second]);
  assert.deepEqual(firstOutcome, { cancelled: true });
  assert.equal(secondOutcome.cancelled, false);
  assert.equal(secondOutcome.probe.vramLabel, "~950 mb vram · cuda");

  const third = bridge.probeMeetingAudio("c.m4a", true, false);
  bridge.cancelMeetingProbe();
  pending[2].resolve({
    durationSec: 60,
    durationLabel: "00:01:00",
    fileSizeBytes: 1024,
    estimatedVramMb: 0,
    vramLabel: "0 mb vram · cloud",
  });
  assert.deepEqual(await third, { cancelled: true });

  bridge.dispose();
});

test("KothaBridge prevents late hydrate listeners from leaking after StrictMode dispose", async () => {
  let releaseStatus;
  const transport = makeBaseTransport().handle(
    "get_dictation_state",
    () =>
      new Promise((resolve) => {
        releaseStatus = resolve;
      }),
  );
  const bridge = new KothaBridge(transport);

  const inFlight = bridge.hydrate();
  bridge.dispose();
  releaseStatus("idle");
  await inFlight;

  assert.equal(transport.listenerCount(), 0);
  assert.equal(bridge.getSnapshot().hydrated, false);
});

test("KothaBridge leaves hydrated false and cleans listeners when listener registration throws", async () => {
  const transport = makeBaseTransport();
  const originalListen = transport.listen.bind(transport);
  let calls = 0;
  transport.listen = async (event, handler) => {
    calls += 1;
    if (calls === 3) {
      throw new Error("listen boom");
    }
    return originalListen(event, handler);
  };
  const bridge = new KothaBridge(transport);

  await bridge.hydrate();
  assert.equal(bridge.getSnapshot().hydrated, false);
  assert.match(bridge.getSnapshot().bootError ?? "", /listen boom/);
  assert.equal(transport.listenerCount(), 0);
});

test("KothaBridge displays 0 mb vram · cpu without gpu prefix for active TinyASR worker", async () => {
  const transport = makeBaseTransport({
    settings: { ...DEFAULT_SETTINGS, mode: "local", localModelId: "cpu-model" },
    models: [
      {
        id: "cpu-model",
        name: "tinyasr cpu",
        filename: "tinyasr.tzf",
        sizeLabel: "~37 mb",
        description: "desc",
        downloadUrl: "https://example.com/tinyasr.tzf.gz",
        role: "codeSwitch",
        engine: "tinyAsr",
        supportsTimestamps: true,
        recommended: false,
        installed: true,
        fileSizeBytes: 42_000_000,
      },
    ],
    worker: { running: true, device: "0 mb vram · cpu", modelPath: "tinyasr.tzf" },
  });
  const bridge = new KothaBridge(transport);

  await bridge.hydrate();
  const snap = bridge.getSnapshot();

  assert.equal(snap.activeEngine, "cpu");
  assert.equal(snap.vramStatusLabel, "0 mb vram · cpu");
  assert.equal(snap.vramDotClass, "idle");

  bridge.dispose();
});
