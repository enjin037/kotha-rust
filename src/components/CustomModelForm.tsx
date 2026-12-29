import { useState } from "react";
import { open } from "@tauri-apps/plugin-dialog";
import type {
  CustomLocalImportRequest,
  CustomUrlImportRequest,
  ModelDownloadProgress,
  ModelRole,
} from "../types";

const CUSTOM_ROLE_OPTIONS: Array<{ id: ModelRole; label: string }> = [
  { id: "codeSwitch", label: "bangla + english" },
  { id: "banglaOnly", label: "bangla only" },
  { id: "englishOnly", label: "english only" },
];

interface CustomModelFormProps {
  downloadProgress: ModelDownloadProgress | null;
  onImportLocal: (req: CustomLocalImportRequest) => Promise<string>;
  onDownloadUrl: (req: CustomUrlImportRequest) => Promise<string>;
  onModelAdded: (modelId: string, displayName: string) => Promise<void>;
  onBusyChange?: (busy: boolean) => void;
  onError: (message: string) => void;
  onClearMessages: () => void;
}

export function CustomModelForm({
  downloadProgress,
  onImportLocal,
  onDownloadUrl,
  onModelAdded,
  onBusyChange,
  onError,
  onClearMessages,
}: CustomModelFormProps) {
  const [mode, setMode] = useState<"local" | "url">("local");
  const [name, setName] = useState<string>("");
  const [role, setRole] = useState<ModelRole>("codeSwitch");
  const [timestamps, setTimestamps] = useState<boolean>(true);
  const [filePath, setFilePath] = useState<string>("");
  const [mmprojPath, setMmprojPath] = useState<string>("");
  const [url, setUrl] = useState<string>("");
  const [mmprojUrl, setMmprojUrl] = useState<string>("");
  const [busy, setBusy] = useState<boolean>(false);

  function updateBusy(next: boolean) {
    setBusy(next);
    onBusyChange?.(next);
  }

  function handleRoleChange(nextRole: ModelRole) {
    setRole(nextRole);
    setTimestamps(nextRole !== "banglaOnly");
  }

  async function handlePickFile(isMmproj: boolean) {
    onClearMessages();
    try {
      const picked = await open({
        multiple: false,
        title: isMmproj ? "select mmproj.gguf audio projector" : "select .bin (ggml) or .gguf model",
        filters: isMmproj
          ? [{ name: "GGUF Projector", extensions: ["gguf"] }]
          : [{ name: "Whisper GGML / GGUF", extensions: ["bin", "gguf"] }],
      });
      if (typeof picked === "string" && picked.trim()) {
        if (isMmproj) {
          setMmprojPath(picked.trim());
        } else {
          setFilePath(picked.trim());
          if (!name.trim()) {
            const base = picked.trim().split(/[\\/]/).pop() ?? "";
            setName(base.replace(/\.(bin|gguf)$/i, ""));
          }
        }
      }
    } catch (err) {
      onError(String(err).toLowerCase());
    }
  }

  async function handleSubmit(event: React.FormEvent) {
    event.preventDefault();
    onClearMessages();
    updateBusy(true);
    try {
      const trimmedName = name.trim();
      let modelId: string;
      if (mode === "local") {
        modelId = await onImportLocal({
          name: trimmedName,
          filePath: filePath.trim(),
          mmprojPath: mmprojPath.trim() ? mmprojPath.trim() : null,
          role,
          supportsTimestamps: timestamps,
        });
      } else {
        modelId = await onDownloadUrl({
          name: trimmedName,
          url: url.trim(),
          mmprojUrl: mmprojUrl.trim() ? mmprojUrl.trim() : null,
          role,
          supportsTimestamps: timestamps,
        });
      }
      await onModelAdded(modelId, trimmedName);
      setName("");
      setFilePath("");
      setMmprojPath("");
      setUrl("");
      setMmprojUrl("");
    } catch (err) {
      onError(String(err).toLowerCase());
    } finally {
      updateBusy(false);
    }
  }

  return (
    <form className="inline-disclosure-col wash-card" onSubmit={handleSubmit}>
      <div className="editorial-subrow">
        <div className="editorial-row-actions" role="radiogroup" aria-label="custom model source">
          <button
            type="button"
            role="radio"
            aria-checked={mode === "local"}
            className={`tactile-chip chip-sm ${mode === "local" ? "is-active" : ""}`}
            onClick={() => setMode("local")}
            disabled={busy}
          >
            import local file
          </button>
          <button
            type="button"
            role="radio"
            aria-checked={mode === "url"}
            className={`tactile-chip chip-sm ${mode === "url" ? "is-active" : ""}`}
            onClick={() => setMode("url")}
            disabled={busy}
          >
            download from url
          </button>
        </div>
        <span className="mono-caption">
          {mode === "local"
            ? "in-place path · zero disk copy"
            : "auto-converts hf /blob/ → /resolve/"}
        </span>
      </div>

      <input
        type="text"
        className="editorial-input"
        value={name}
        onChange={(e) => setName(e.target.value)}
        placeholder="display name (e.g. whisper medium bn-en-cs)…"
        required
        disabled={busy}
      />

      {mode === "local" ? (
        <>
          <div className="inline-disclosure">
            <input
              type="text"
              className="editorial-input"
              value={filePath}
              onChange={(e) => setFilePath(e.target.value)}
              placeholder="path to .bin (whisper ggml) or .gguf model…"
              required
              disabled={busy}
            />
            <button
              type="button"
              className="tactile-chip chip-sm"
              onClick={() => handlePickFile(false)}
              disabled={busy}
            >
              browse
            </button>
          </div>
          {filePath.toLowerCase().endsWith(".gguf") && (
            <div className="inline-disclosure">
              <input
                type="text"
                className="editorial-input"
                value={mmprojPath}
                onChange={(e) => setMmprojPath(e.target.value)}
                placeholder="path to mmproj.gguf audio projector…"
                disabled={busy}
              />
              <button
                type="button"
                className="tactile-chip chip-sm"
                onClick={() => handlePickFile(true)}
                disabled={busy}
              >
                browse mmproj
              </button>
            </div>
          )}
        </>
      ) : (
        <>
          <input
            type="url"
            className="editorial-input"
            value={url}
            onChange={(e) => setUrl(e.target.value)}
            placeholder="https://huggingface.co/.../model.bin or .gguf"
            required
            disabled={busy}
          />
          {url.toLowerCase().includes(".gguf") && (
            <input
              type="url"
              className="editorial-input"
              value={mmprojUrl}
              onChange={(e) => setMmprojUrl(e.target.value)}
              placeholder="https://huggingface.co/.../mmproj.gguf (required for gguf)"
              disabled={busy}
            />
          )}
        </>
      )}

      <div className="editorial-subrow">
        <div className="editorial-row-actions" role="radiogroup" aria-label="custom model role">
          {CUSTOM_ROLE_OPTIONS.map((roleOpt) => (
            <button
              key={roleOpt.id}
              type="button"
              role="radio"
              aria-checked={role === roleOpt.id}
              className={`tactile-chip chip-sm ${role === roleOpt.id ? "is-active" : ""}`}
              onClick={() => handleRoleChange(roleOpt.id)}
              disabled={busy}
            >
              {roleOpt.label}
            </button>
          ))}
          <span className="chip-divider" aria-hidden="true" />
          <button
            type="button"
            className={`tactile-chip chip-sm ${timestamps ? "is-active" : ""}`}
            onClick={() => setTimestamps((v) => !v)}
            disabled={busy}
            title="enable if this model supports segment timestamps for meeting sessions"
          >
            timestamps · {timestamps ? "on" : "off"}
          </button>
        </div>

        <button
          type="submit"
          className="cta-pill cta-pill-primary cta-pill-sm"
          disabled={busy}
        >
          {busy
            ? mode === "url"
              ? "downloading…"
              : "validating…"
            : mode === "url"
              ? "download & validate"
              : "import model"}
        </button>
      </div>

      {busy && downloadProgress && (
        <div
          className={`hairline-progress ${
            downloadProgress.percent === null ? "is-indeterminate" : ""
          }`}
        >
          <div
            className="hairline-progress-fill"
            style={
              downloadProgress.percent !== null
                ? { transform: `scaleX(${downloadProgress.percent / 100})` }
                : undefined
            }
          />
        </div>
      )}
    </form>
  );
}
