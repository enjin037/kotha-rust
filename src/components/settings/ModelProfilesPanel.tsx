import { useState } from "react";
import { useKothaBridge, useKothaSnapshot } from "../../bridgeContext";
import type { GpuBackend, ModelCatalogEntry } from "../../types";
import { DEFAULT_LOCAL_MODEL_ID, formatMb } from "../../utils";
import { CustomModelForm } from "../CustomModelForm";
import type { SettingsPanelProps } from "./shared";

const GPU_BACKEND_OPTIONS: Array<{ value: GpuBackend; label: string; hint: string }> = [
  { value: "vulkan", label: "vulkan", hint: "vulkan gpu backend (amd / intel / nvidia)" },
  { value: "cuda", label: "cuda (nvidia)", hint: "nvidia cuda backend" },
];

export function ModelProfilesPanel({
  saving,
  setFeedback,
  setError,
  patchSettings,
}: SettingsPanelProps) {
  const bridge = useKothaBridge();
  const { settings, models, downloadProgress, workerStatus } = useKothaSnapshot();
  const [addingCustomModel, setAddingCustomModel] = useState<boolean>(false);
  const [customBusy, setCustomBusy] = useState<boolean>(false);

  async function triggerDownload(model: ModelCatalogEntry) {
    setError(null);
    setFeedback(null);
    try {
      await bridge.downloadModel(model.id);
      const saved = await bridge.patchSettings({ localModelId: model.id });
      const target =
        model.engine === "tinyAsr"
          ? "0 mb vram cpu dictation"
          : `${saved.gpuBackend} gpu dictation`;
      setFeedback(`model '${model.id}' downloaded and active for ${target}.`);
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function triggerDelete(model: ModelCatalogEntry) {
    setError(null);
    setFeedback(null);
    try {
      await bridge.deleteModel(model.id);
      if (model.isCustom && bridge.getSnapshot().settings.localModelId === model.id) {
        await bridge.patchSettings({ localModelId: DEFAULT_LOCAL_MODEL_ID });
      }
      if (model.customSource === "localPath") {
        setFeedback(`removed '${model.name}' from kotha (your local file was not deleted).`);
      } else {
        setFeedback(`removed local model '${model.name}'.`);
      }
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function handleCustomModelAdded(modelId: string, displayName: string) {
    await bridge.patchSettings({ localModelId: modelId });
    setFeedback(`custom model '${displayName.toLowerCase()}' added and selected.`);
    setAddingCustomModel(false);
  }

  return (
    <div className="editorial-row">
      <div className="editorial-row-main">
        <div>
          <div className="editorial-row-title">
            local offline models · {settings.gpuBackend === "cuda" ? "cuda (nvidia)" : "vulkan gpu"}
          </div>
          <div className="editorial-row-desc">
            pre-warms on dictation start for instant responses and terminates after 5 minutes idle
            so optimus dgpus return to d3cold sleep.
          </div>
        </div>
        <div className="editorial-row-actions">
          <div className="editorial-row-actions" role="radiogroup" aria-label="gpu backend">
            {GPU_BACKEND_OPTIONS.map((opt) => {
              const isActive =
                opt.value === "cuda"
                  ? settings.gpuBackend === "cuda"
                  : settings.gpuBackend !== "cuda";
              return (
                <button
                  key={opt.value}
                  type="button"
                  role="radio"
                  aria-checked={isActive}
                  className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                  onClick={() => patchSettings({ gpuBackend: opt.value })}
                  disabled={Boolean(downloadProgress) || saving}
                  title={opt.hint}
                >
                  {opt.label}
                </button>
              );
            })}
          </div>
          <span className="chip-divider" aria-hidden="true" />
          <span className={`accent-tag ${workerStatus.running ? "tag-lilac" : "tag-muted"}`}>
            {workerStatus.running
              ? `active (${(workerStatus.device ?? "gpu").toLowerCase()})`
              : "0 mb vram · idle"}
          </span>
          {workerStatus.running && (
            <button
              type="button"
              className="tactile-chip chip-sm"
              onClick={() => {
                bridge.unloadWorker().catch((err) => setError(String(err).toLowerCase()));
              }}
            >
              {(workerStatus.device ?? "").toLowerCase().includes("0 mb vram")
                ? "unload cpu"
                : "unload gpu"}
            </button>
          )}
          <button
            type="button"
            className={`tactile-chip chip-sm ${addingCustomModel ? "is-active" : ""}`}
            onClick={() => setAddingCustomModel((v) => !v)}
            disabled={Boolean(downloadProgress) || customBusy}
          >
            {addingCustomModel ? "close" : "+ add custom model"}
          </button>
        </div>
      </div>

      {addingCustomModel && (
        <CustomModelForm
          downloadProgress={downloadProgress}
          onImportLocal={(req) => bridge.importCustomLocalModel(req)}
          onDownloadUrl={(req) => bridge.downloadCustomUrlModel(req)}
          onModelAdded={handleCustomModelAdded}
          onBusyChange={setCustomBusy}
          onError={setError}
          onClearMessages={() => {
            setError(null);
            setFeedback(null);
          }}
        />
      )}

      <div className="model-grid">
        {models.map((m) => {
          const isDownloading = downloadProgress?.modelId === m.id;
          const isSelected = settings.localModelId === m.id;
          return (
            <div
              key={m.id}
              className={`model-card ${isSelected ? "is-selected" : ""} ${
                isDownloading ? "is-downloading" : ""
              }`}
              onClick={() => patchSettings({ localModelId: m.id })}
              role="button"
              tabIndex={0}
              onKeyDown={(e) => {
                if (e.key === "Enter" || e.key === " ") {
                  e.preventDefault();
                  patchSettings({ localModelId: m.id });
                }
              }}
            >
              <div className="model-card-top">
                <div className="model-card-name">{m.name.toLowerCase()}</div>
                <span className="mono-caption">{m.sizeLabel.toLowerCase()}</span>
              </div>

              <p className="model-card-desc">{m.description.toLowerCase()}</p>

              {isDownloading && downloadProgress && (
                <span className="mono-caption">
                  {formatMb(downloadProgress.downloadedBytes)}
                  {downloadProgress.totalBytes
                    ? ` / ${formatMb(downloadProgress.totalBytes)}`
                    : ""}
                </span>
              )}

              <div className="model-card-footer" onClick={(e) => e.stopPropagation()}>
                <div className="model-card-tags">
                  <span className="accent-tag tag-muted">
                    {m.role === "codeSwitch"
                      ? "bangla + english"
                      : m.role === "banglaOnly"
                        ? "bangla only"
                        : "english only"}
                  </span>
                  {m.engine === "gemma4Audio" && (
                    <span className="accent-tag tag-lilac">speech-llm</span>
                  )}
                  {m.engine === "tinyAsr" && (
                    <span className="accent-tag tag-muted">cpu · 0 mb vram</span>
                  )}
                  {!m.supportsTimestamps && (
                    <span className="accent-tag tag-muted">dictation only</span>
                  )}
                  {m.isCustom && (
                    <span className="accent-tag tag-muted">
                      {m.customSource === "localPath" ? "custom · local" : "custom · url"}
                    </span>
                  )}
                  {m.recommended && <span className="accent-tag tag-lilac">recommended</span>}
                  {m.installed && <span className="accent-tag tag-sun">installed</span>}
                </div>

                {m.isCustom ? (
                  <button
                    type="button"
                    className="tactile-chip chip-sm"
                    onClick={() => triggerDelete(m)}
                    disabled={Boolean(downloadProgress)}
                    title={
                      m.customSource === "localPath"
                        ? "removes from kotha without deleting your file on disk"
                        : "removes from kotha and deletes the downloaded file"
                    }
                  >
                    {m.customSource === "localPath" ? "remove" : "delete"}
                  </button>
                ) : m.installed ? (
                  <button
                    type="button"
                    className="tactile-chip chip-sm"
                    onClick={() => triggerDelete(m)}
                    disabled={Boolean(downloadProgress)}
                  >
                    delete
                  </button>
                ) : (
                  <button
                    type="button"
                    className="tactile-chip chip-sm is-active"
                    onClick={() => triggerDownload(m)}
                    disabled={Boolean(downloadProgress)}
                  >
                    {isDownloading ? "downloading…" : "download"}
                  </button>
                )}
              </div>

              {isDownloading && downloadProgress && (
                <div
                  className={`model-card-bottom-progress ${
                    downloadProgress.percent === null ? "is-indeterminate" : ""
                  }`}
                  aria-hidden="true"
                >
                  <div
                    className="model-card-bottom-progress-fill"
                    style={
                      downloadProgress.percent !== null
                        ? { transform: `scaleX(${downloadProgress.percent / 100})` }
                        : undefined
                    }
                  />
                </div>
              )}
            </div>
          );
        })}
      </div>
    </div>
  );
}
