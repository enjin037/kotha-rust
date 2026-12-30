import type {
  AppSettings,
  CustomLocalImportRequest,
  CustomUrlImportRequest,
  DiarizationDownloadPayload,
  DiarizationStatus,
  DictationCompletedPayload,
  DictationErrorPayload,
  DictationEventPayload,
  DictationStatus,
  EngineKind,
  MeetingAudioProbe,
  MeetingJobResult,
  MeetingMomentsResult,
  MeetingProgressEvent,
  ModelCatalogEntry,
  ModelDownloadProgress,
  UpdateCheckResult,
  UpdateDownloadProgress,
  VocabPackInfo,
  WorkerStatusInfo,
} from "./types.ts";
import { DEFAULT_LOCAL_MODEL_ID, resolveActiveEngineBadge } from "./utils.ts";

export type UnlistenFn = () => void;
export type WindowAction = "minimize" | "maximize" | "hide";
export type VramDotClass = "listening" | "transcribing" | "gpu" | "idle";

export interface IpcTransport {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn>;
  windowAction?(action: WindowAction): Promise<void>;
}

export interface MeetingJobPayload {
  audioPath: string;
  cloud: boolean;
  diarize: boolean;
  polish: boolean;
}

export type MeetingProbeOutcome =
  | { cancelled: true }
  | { cancelled: false; probe: MeetingAudioProbe };

export interface KothaSnapshot {
  hydrated: boolean;
  bootError: string | null;
  status: DictationStatus;
  settings: AppSettings;
  hasApiKey: boolean;
  models: ModelCatalogEntry[];
  vocabPacks: VocabPackInfo[];
  inputDevices: string[];
  downloadProgress: ModelDownloadProgress | null;
  diarStatus: DiarizationStatus | null;
  diarDownloading: DiarizationDownloadPayload | null;
  workerStatus: WorkerStatusInfo;
  lastResult: DictationCompletedPayload | null;
  lastEngineKind: EngineKind | null;
  completedSeq: number;
  engineFallbackFlashing: boolean;
  fallbackFlashSeq: number;
  dictationError: string | null;
  updateDownloading: UpdateDownloadProgress | null;
  meetingProgress: MeetingProgressEvent | null;
  activeEngine: EngineKind;
  vramStatusLabel: string;
  vramDotClass: VramDotClass;
}

export interface KothaBridgeOptions {
  fallbackFlashMs?: number;
}

export const DEFAULT_SETTINGS: AppSettings = {
  mode: "auto",
  customVocabulary: [],
  hotkey: "Ctrl+Alt+Space",
  triggerMode: "toggle",
  autoStopOnPause: false,
  autoPaste: true,
  restoreClipboard: true,
  localModelId: DEFAULT_LOCAL_MODEL_ID,
  gpuBackend: "vulkan",
  workerIdleUnloadSecs: 300,
  outputStyle: "mixedScript",
  cursorModeEnabled: false,
  activeVocabPacks: [],
  batterySaver: false,
  englishSpellFix: true,
  phoneticKeyboardEnabled: false,
  phoneticHotkey: "Ctrl+Alt+B",
  phoneticPauseInCode: true,
  phoneticBanglaDigits: true,
  bodyFontPreset: "jakarta-siliguri",
  customBodyFont: null,
  inputDeviceName: null,
  launchOnLogin: false,
  meetingCloud: false,
  meetingDiarize: true,
  meetingPolish: false,
  meetingOutputDir: null,
};

const EMPTY_WORKER_STATUS: WorkerStatusInfo = {
  running: false,
  device: null,
  modelPath: null,
};

function computeDerived(
  base: Omit<KothaSnapshot, "activeEngine" | "vramStatusLabel" | "vramDotClass">,
): Pick<KothaSnapshot, "activeEngine" | "vramStatusLabel" | "vramDotClass"> {
  const lowerDevice = (base.workerStatus.device ?? "").toLowerCase();
  const isCpuZeroVram = base.workerStatus.running && lowerDevice.includes("0 mb vram");

  const vramStatusLabel =
    base.status === "listening"
      ? "listening"
      : base.status === "transcribing"
        ? "transcribing…"
        : base.workerStatus.running
          ? isCpuZeroVram
            ? lowerDevice
            : `gpu · ${lowerDevice || "active"}`
          : "0 mb vram · idle";

  const vramDotClass: VramDotClass =
    base.status === "listening"
      ? "listening"
      : base.status === "transcribing"
        ? "transcribing"
        : base.workerStatus.running && !isCpuZeroVram
          ? "gpu"
          : "idle";

  const selectedModel = base.models.find((m) => m.id === base.settings.localModelId);
  const activeEngine = resolveActiveEngineBadge({
    mode: base.settings.mode,
    gpuBackend: base.settings.gpuBackend,
    selectedModelEngine: selectedModel?.engine,
    hasApiKey: base.hasApiKey,
    workerRunning: base.workerStatus.running,
    workerDevice: base.workerStatus.device,
    lastEngineKind: base.lastEngineKind,
  });

  return { activeEngine, vramStatusLabel, vramDotClass };
}

function buildSnapshot(
  base: Omit<KothaSnapshot, "activeEngine" | "vramStatusLabel" | "vramDotClass">,
): KothaSnapshot {
  return {
    ...base,
    ...computeDerived(base),
  };
}

/**
 * Deep frontend state & IPC coordinator over an injectable `IpcTransport`.
 * Owns hydration, non-high-frequency event subscriptions, mutations, fallback
 * badge timing, and sequence-based Meeting Session probe cancellation.
 *
 * High-frequency `dictation-audio-level` stays strictly leaf-scoped in
 * `DictationView` and `HudWindow` so 20 Hz RMS updates never re-render App.
 */
export class KothaBridge {
  private readonly transport: IpcTransport;
  private readonly fallbackFlashMs: number;
  private readonly listeners = new Set<() => void>();
  private unlisteners: UnlistenFn[] = [];
  private fallbackTimer: ReturnType<typeof setTimeout> | null = null;
  private hydrateGeneration = 0;
  private gpuRefreshSeq = 0;
  private meetingProbeSeq = 0;
  private disposed = false;
  private state: KothaSnapshot;

  constructor(transport: IpcTransport, options: KothaBridgeOptions = {}) {
    this.transport = transport;
    this.fallbackFlashMs = options.fallbackFlashMs ?? 1450;
    this.state = buildSnapshot({
      hydrated: false,
      bootError: null,
      status: "idle",
      settings: { ...DEFAULT_SETTINGS, customVocabulary: [], activeVocabPacks: [] },
      hasApiKey: false,
      models: [],
      vocabPacks: [],
      inputDevices: [],
      downloadProgress: null,
      diarStatus: null,
      diarDownloading: null,
      workerStatus: { ...EMPTY_WORKER_STATUS },
      lastResult: null,
      lastEngineKind: null,
      completedSeq: 0,
      engineFallbackFlashing: false,
      fallbackFlashSeq: 0,
      dictationError: null,
      updateDownloading: null,
      meetingProgress: null,
    });
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener);
    return () => {
      this.listeners.delete(listener);
    };
  };

  getSnapshot = (): KothaSnapshot => this.state;

  private update(
    patch: Partial<Omit<KothaSnapshot, "activeEngine" | "vramStatusLabel" | "vramDotClass">>,
  ): void {
    const nextBase = {
      hydrated: patch.hydrated ?? this.state.hydrated,
      bootError: patch.bootError !== undefined ? patch.bootError : this.state.bootError,
      status: patch.status ?? this.state.status,
      settings: patch.settings ?? this.state.settings,
      hasApiKey: patch.hasApiKey ?? this.state.hasApiKey,
      models: patch.models ?? this.state.models,
      vocabPacks: patch.vocabPacks ?? this.state.vocabPacks,
      inputDevices: patch.inputDevices ?? this.state.inputDevices,
      downloadProgress:
        patch.downloadProgress !== undefined
          ? patch.downloadProgress
          : this.state.downloadProgress,
      diarStatus: patch.diarStatus !== undefined ? patch.diarStatus : this.state.diarStatus,
      diarDownloading:
        patch.diarDownloading !== undefined
          ? patch.diarDownloading
          : this.state.diarDownloading,
      workerStatus: patch.workerStatus ?? this.state.workerStatus,
      lastResult: patch.lastResult !== undefined ? patch.lastResult : this.state.lastResult,
      lastEngineKind:
        patch.lastEngineKind !== undefined ? patch.lastEngineKind : this.state.lastEngineKind,
      completedSeq: patch.completedSeq ?? this.state.completedSeq,
      engineFallbackFlashing:
        patch.engineFallbackFlashing ?? this.state.engineFallbackFlashing,
      fallbackFlashSeq: patch.fallbackFlashSeq ?? this.state.fallbackFlashSeq,
      dictationError:
        patch.dictationError !== undefined ? patch.dictationError : this.state.dictationError,
      updateDownloading:
        patch.updateDownloading !== undefined
          ? patch.updateDownloading
          : this.state.updateDownloading,
      meetingProgress:
        patch.meetingProgress !== undefined
          ? patch.meetingProgress
          : this.state.meetingProgress,
    };
    this.state = buildSnapshot(nextBase);
    for (const listener of this.listeners) {
      listener();
    }
  }

  private clearFallbackTimer(): void {
    if (this.fallbackTimer !== null) {
      clearTimeout(this.fallbackTimer);
      this.fallbackTimer = null;
    }
  }

  private triggerFallbackFlash(): void {
    this.clearFallbackTimer();
    this.update({
      engineFallbackFlashing: true,
      fallbackFlashSeq: this.state.fallbackFlashSeq + 1,
    });
    this.fallbackTimer = setTimeout(() => {
      this.fallbackTimer = null;
      if (!this.disposed) {
        this.update({ engineFallbackFlashing: false });
      }
    }, this.fallbackFlashMs);
  }

  private async refreshGpuBackendState(generation: number): Promise<void> {
    const seq = ++this.gpuRefreshSeq;
    const [refreshedModels, refreshedWorker] = await Promise.all([
      this.transport.invoke<ModelCatalogEntry[]>("list_models"),
      this.transport.invoke<WorkerStatusInfo>("get_worker_status"),
    ]);
    if (this.disposed || generation !== this.hydrateGeneration || seq !== this.gpuRefreshSeq) {
      return;
    }
    this.update({
      models: refreshedModels,
      workerStatus: refreshedWorker,
    });
  }

  private async applySettingsTransition(
    next: AppSettings,
    generation: number,
    swallowRefreshError: boolean,
  ): Promise<void> {
    const prev = this.state.settings;
    const backendChanged = prev.gpuBackend !== next.gpuBackend;
    const resetEngine = prev.mode !== next.mode || backendChanged;
    this.update({
      settings: next,
      lastEngineKind: resetEngine ? null : this.state.lastEngineKind,
    });
    if (backendChanged) {
      const refresh = this.refreshGpuBackendState(generation);
      if (swallowRefreshError) {
        await refresh.catch(() => {});
      } else {
        await refresh;
      }
    }
  }

  private async withProgress<T>(
    setInitial: () => void,
    clear: () => void,
    work: () => Promise<T>,
  ): Promise<T> {
    setInitial();
    try {
      return await work();
    } finally {
      clear();
    }
  }

  async hydrate(): Promise<void> {
    this.dispose();
    this.disposed = false;
    const generation = this.hydrateGeneration;
    const localUnlisteners: UnlistenFn[] = [];

    const cleanupLocal = () => {
      for (const unlisten of localUnlisteners) {
        unlisten();
      }
      localUnlisteners.length = 0;
    };

    try {
      const [
        initialStatus,
        loadedSettings,
        keyPresent,
        catalog,
        vocabPacks,
        worker,
        diar,
        devices,
      ] = await Promise.all([
        this.transport.invoke<DictationStatus>("get_dictation_state"),
        this.transport.invoke<AppSettings>("get_settings"),
        this.transport.invoke<boolean>("has_api_key"),
        this.transport.invoke<ModelCatalogEntry[]>("list_models"),
        this.transport.invoke<VocabPackInfo[]>("list_vocab_packs"),
        this.transport.invoke<WorkerStatusInfo>("get_worker_status"),
        this.transport.invoke<DiarizationStatus>("get_diarization_status").catch(() => null),
        this.transport.invoke<string[]>("list_input_devices").catch(() => []),
      ]);

      if (this.disposed || generation !== this.hydrateGeneration) {
        return;
      }

      this.update({
        bootError: null,
        status: initialStatus,
        settings: loadedSettings,
        hasApiKey: keyPresent,
        models: catalog,
        vocabPacks,
        workerStatus: worker,
        diarStatus: diar,
        inputDevices: devices,
      });

      const register = async <T>(
        event: string,
        handler: (payload: T) => void | Promise<void>,
      ) => {
        const unlisten = await this.transport.listen<T>(event, (payload) => {
          if (this.disposed || generation !== this.hydrateGeneration) {
            return;
          }
          void handler(payload);
        });
        if (this.disposed || generation !== this.hydrateGeneration) {
          unlisten();
          return;
        }
        localUnlisteners.push(unlisten);
      };

      await Promise.all([
        register<AppSettings>("settings-changed", async (payload) => {
          await this.applySettingsTransition(payload, generation, true);
        }),
        register<DictationEventPayload>("dictation-state-changed", (payload) => {
          this.update({
            status: payload.status,
            dictationError: payload.status === "listening" ? null : this.state.dictationError,
          });
        }),
        register<DictationCompletedPayload>("dictation-completed", async (payload) => {
          this.update({
            lastResult: payload,
            lastEngineKind: payload.engineKind,
            completedSeq: this.state.completedSeq + 1,
            dictationError: null,
          });

          if (payload.fallbackUsed) {
            this.triggerFallbackFlash();
          }

          const refreshed = await this.transport
            .invoke<WorkerStatusInfo>("get_worker_status")
            .catch(() => null);
          if (refreshed && !this.disposed && generation === this.hydrateGeneration) {
            this.update({ workerStatus: refreshed });
          }
        }),
        register<WorkerStatusInfo>("worker-status-changed", (payload) => {
          this.update({ workerStatus: payload });
        }),
        register<DictationErrorPayload>("dictation-error", (payload) => {
          this.update({ dictationError: payload.message.toLowerCase() });
        }),
        register<ModelDownloadProgress>("model-download-progress", (payload) => {
          this.update({ downloadProgress: payload });
        }),
        register<DiarizationDownloadPayload>("diarization-download-progress", (payload) => {
          this.update({ diarDownloading: payload });
        }),
        register<UpdateDownloadProgress>("update-download-progress", (payload) => {
          this.update({ updateDownloading: payload });
        }),
        register<MeetingProgressEvent>("meeting-progress", (payload) => {
          this.update({ meetingProgress: payload });
        }),
      ]);

      if (this.disposed || generation !== this.hydrateGeneration) {
        cleanupLocal();
        return;
      }

      this.unlisteners = localUnlisteners;
      this.update({ hydrated: true });
    } catch (err) {
      const stillCurrent = !this.disposed && generation === this.hydrateGeneration;
      if (stillCurrent) {
        this.hydrateGeneration += 1;
      }
      cleanupLocal();
      if (stillCurrent) {
        this.update({ hydrated: false, bootError: String(err).toLowerCase() });
      }
    }
  }

  dispose(): void {
    this.disposed = true;
    this.hydrateGeneration += 1;
    this.meetingProbeSeq += 1;
    this.clearFallbackTimer();
    const toClean = this.unlisteners;
    this.unlisteners = [];
    for (const unlisten of toClean) {
      unlisten();
    }
  }

  clearBootError(): void {
    this.update({ bootError: null });
  }

  clearDictationError(): void {
    this.update({ dictationError: null });
  }

  async toggleDictation(): Promise<DictationStatus> {
    this.update({ dictationError: null });
    const next = await this.transport.invoke<DictationStatus>("toggle_dictation");
    this.update({ status: next });
    return next;
  }

  async saveSettings(next: AppSettings): Promise<AppSettings> {
    const generation = this.hydrateGeneration;
    const saved = await this.transport.invoke<AppSettings>("save_settings", {
      newSettings: next,
    });
    await this.applySettingsTransition(saved, generation, false);
    return saved;
  }

  async patchSettings(partial: Partial<AppSettings>): Promise<AppSettings> {
    return this.saveSettings({ ...this.state.settings, ...partial });
  }

  async saveApiKey(apiKey: string): Promise<void> {
    await this.transport.invoke("set_api_key", { apiKey });
    this.update({ hasApiKey: true, lastEngineKind: null, dictationError: null });
  }

  async clearApiKey(): Promise<void> {
    await this.transport.invoke("clear_api_key");
    this.update({ hasApiKey: false, lastEngineKind: null });
  }

  async downloadModel(modelId: string): Promise<ModelCatalogEntry[]> {
    return this.withProgress(
      () =>
        this.update({
          downloadProgress: { modelId, downloadedBytes: 0, totalBytes: null, percent: 0 },
        }),
      () => this.update({ downloadProgress: null }),
      async () => {
        const updated = await this.transport.invoke<ModelCatalogEntry[]>("download_model", {
          modelId,
        });
        this.update({ models: updated });
        return updated;
      },
    );
  }

  async deleteModel(modelId: string): Promise<ModelCatalogEntry[]> {
    const updated = await this.transport.invoke<ModelCatalogEntry[]>("delete_model", {
      modelId,
    });
    this.update({ models: updated });
    return updated;
  }

  async importCustomLocalModel(req: CustomLocalImportRequest): Promise<string> {
    const [modelId, updated] = await this.transport.invoke<[string, ModelCatalogEntry[]]>(
      "import_custom_local_model",
      { request: req },
    );
    this.update({ models: updated });
    return modelId;
  }

  async downloadCustomUrlModel(req: CustomUrlImportRequest): Promise<string> {
    return this.withProgress(
      () =>
        this.update({
          downloadProgress: {
            modelId: "custom-download",
            downloadedBytes: 0,
            totalBytes: null,
            percent: 0,
          },
        }),
      () => this.update({ downloadProgress: null }),
      async () => {
        const [modelId, updated] = await this.transport.invoke<[string, ModelCatalogEntry[]]>(
          "download_custom_url_model",
          { request: req },
        );
        this.update({ models: updated });
        return modelId;
      },
    );
  }

  async unloadWorker(): Promise<WorkerStatusInfo> {
    const updated = await this.transport.invoke<WorkerStatusInfo>("unload_local_worker");
    this.update({ workerStatus: updated });
    return updated;
  }

  async downloadDiarization(): Promise<DiarizationStatus> {
    return this.withProgress(
      () => this.update({ diarDownloading: { label: "starting download…", percent: 0 } }),
      () => this.update({ diarDownloading: null }),
      async () => {
        const updated = await this.transport.invoke<DiarizationStatus>(
          "download_diarization_models",
        );
        this.update({ diarStatus: updated });
        return updated;
      },
    );
  }

  async refreshInputDevices(): Promise<string[]> {
    const devices = await this.transport.invoke<string[]>("list_input_devices");
    this.update({ inputDevices: devices });
    return devices;
  }

  cancelMeetingProbe(): void {
    this.meetingProbeSeq += 1;
  }

  async probeMeetingAudio(
    audioPath: string,
    cloud: boolean,
    diarize: boolean,
  ): Promise<MeetingProbeOutcome> {
    const seq = ++this.meetingProbeSeq;
    try {
      const probe = await this.transport.invoke<MeetingAudioProbe>("probe_meeting_audio", {
        audioPath,
        cloud,
        diarize,
      });
      if (seq !== this.meetingProbeSeq) {
        return { cancelled: true };
      }
      return { cancelled: false, probe };
    } catch (err) {
      if (seq !== this.meetingProbeSeq) {
        return { cancelled: true };
      }
      throw err;
    }
  }

  async transcribeMeeting(request: MeetingJobPayload): Promise<MeetingJobResult> {
    this.update({
      meetingProgress: {
        stage: "starting",
        detail: "starting meeting pipeline…",
        percent: null,
      },
    });
    return this.transport.invoke<MeetingJobResult>("transcribe_meeting", { request });
  }

  async extractMeetingMoments(markdown: string): Promise<MeetingMomentsResult> {
    return this.transport.invoke<MeetingMomentsResult>("extract_meeting_moments", {
      markdown,
    });
  }

  async checkForUpdates(): Promise<UpdateCheckResult> {
    return this.transport.invoke<UpdateCheckResult>("check_for_updates");
  }

  async downloadAndLaunchUpdate(
    downloadUrl: string,
    filename: string,
    totalBytes: number | null,
  ): Promise<string> {
    return this.withProgress(
      () =>
        this.update({
          updateDownloading: {
            filename,
            downloadedBytes: 0,
            totalBytes,
            percent: 0,
          },
        }),
      () => this.update({ updateDownloading: null }),
      () =>
        this.transport.invoke<string>("download_and_launch_update", {
          downloadUrl,
          filename,
        }),
    );
  }

  async windowAction(action: WindowAction): Promise<void> {
    if (this.transport.windowAction) {
      await this.transport.windowAction(action);
    }
  }
}

export type InMemoryCommandHandler = (
  args: Record<string, unknown> | undefined,
) => unknown | Promise<unknown>;

/**
 * Pure in-memory `IpcTransport` adapter for deterministic `KothaBridge` tests.
 */
export class InMemoryTransport implements IpcTransport {
  readonly invocations: Array<{ command: string; args?: Record<string, unknown> }> = [];
  readonly windowActions: WindowAction[] = [];
  private readonly handlers = new Map<string, InMemoryCommandHandler>();
  private readonly eventListeners = new Map<string, Set<(payload: unknown) => void>>();

  handle(command: string, handler: InMemoryCommandHandler): this {
    this.handlers.set(command, handler);
    return this;
  }

  async invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
    this.invocations.push({ command, args });
    const handler = this.handlers.get(command);
    if (!handler) {
      throw new Error(`unhandled in-memory command: ${command}`);
    }
    return (await handler(args)) as T;
  }

  async listen<T>(event: string, handler: (payload: T) => void): Promise<UnlistenFn> {
    let bucket = this.eventListeners.get(event);
    if (!bucket) {
      bucket = new Set();
      this.eventListeners.set(event, bucket);
    }
    const wrapped = handler as (payload: unknown) => void;
    bucket.add(wrapped);
    return () => {
      bucket?.delete(wrapped);
      if (bucket && bucket.size === 0) {
        this.eventListeners.delete(event);
      }
    };
  }

  async windowAction(action: WindowAction): Promise<void> {
    this.windowActions.push(action);
  }

  emit<T>(event: string, payload: T): void {
    const bucket = this.eventListeners.get(event);
    if (!bucket) return;
    for (const handler of [...bucket]) {
      handler(payload);
    }
  }

  listenerCount(event?: string): number {
    if (event) {
      return this.eventListeners.get(event)?.size ?? 0;
    }
    let total = 0;
    for (const bucket of this.eventListeners.values()) {
      total += bucket.size;
    }
    return total;
  }

  listenedEvents(): string[] {
    return [...this.eventListeners.keys()];
  }
}
