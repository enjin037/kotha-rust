import { open } from "@tauri-apps/plugin-dialog";
import { useKothaBridge, useKothaSnapshot } from "../../bridgeContext";
import { FolderOpenIcon } from "../Icons";
import type { SettingsPanelProps } from "./shared";

export function MeetingSessionPanel({
  saving,
  setFeedback,
  setError,
  patchSettings,
}: SettingsPanelProps) {
  const bridge = useKothaBridge();
  const { settings, hasApiKey, diarStatus, diarDownloading } = useKothaSnapshot();

  async function handleChooseMeetingFolder() {
    setError(null);
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "select transcript output folder",
      });
      if (typeof picked === "string" && picked.trim()) {
        await patchSettings({ meetingOutputDir: picked.trim() }, "meeting output folder updated.");
      }
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function handleDownloadDiarizationPack() {
    setError(null);
    setFeedback(null);
    try {
      await bridge.downloadDiarization();
      setFeedback("speaker diarization onnx pack installed.");
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  return (
    <div className="editorial-row">
      <div className="editorial-row-main">
        <div>
          <div className="editorial-row-title">meeting sessions</div>
          <div className="editorial-row-desc">
            default pipeline, speaker diarization pack, and markdown transcript output folder.
          </div>
        </div>
        <div className="editorial-row-actions">
          <button
            type="button"
            className={`tactile-chip chip-sm ${!settings.meetingCloud ? "is-active" : ""}`}
            onClick={() => patchSettings({ meetingCloud: false })}
            disabled={saving}
          >
            local {settings.gpuBackend}
          </button>
          <button
            type="button"
            className={`tactile-chip chip-sm ${settings.meetingCloud ? "is-active" : ""}`}
            onClick={() => patchSettings({ meetingCloud: true })}
            disabled={saving}
            title="uploads via gemini files api and deletes immediately after completion or error"
          >
            cloud · auto-delete
          </button>
          <span className="chip-divider" aria-hidden="true" />
          <button
            type="button"
            className={`tactile-chip chip-sm ${settings.meetingDiarize ? "is-active" : ""}`}
            onClick={() => patchSettings({ meetingDiarize: !settings.meetingDiarize })}
            disabled={saving}
          >
            speakers · {settings.meetingDiarize ? "on" : "off"}
          </button>
          <button
            type="button"
            className={`tactile-chip chip-sm ${settings.meetingPolish ? "is-active" : ""}`}
            onClick={() => patchSettings({ meetingPolish: !settings.meetingPolish })}
            disabled={saving || (!hasApiKey && !settings.meetingPolish)}
            title={
              hasApiKey
                ? "writes a cleaned .polished.md via gemini-helium"
                : "add a gemini api key above to enable markdown polish"
            }
          >
            gemini polish · {settings.meetingPolish ? "on" : "off"}
          </button>
        </div>
      </div>

      <div className="editorial-subrow">
        <div className="editorial-subrow-copy">
          <span
            className="mono-caption editorial-path-truncate"
            title={settings.meetingOutputDir ?? "beside audio file"}
          >
            output folder: {settings.meetingOutputDir ?? "beside audio file"}
          </span>
        </div>
        <div className="editorial-row-actions">
          {diarStatus &&
            (diarStatus.installed ? (
              <span className="accent-tag tag-sun">onnx pack installed</span>
            ) : (
              <button
                type="button"
                className="tactile-chip chip-sm chip-lilac"
                onClick={handleDownloadDiarizationPack}
                disabled={Boolean(diarDownloading)}
              >
                {diarDownloading
                  ? `${diarDownloading.label.toLowerCase()} (${diarDownloading.percent}%)`
                  : `download onnx pack · ${diarStatus.sizeLabel.toLowerCase()}`}
              </button>
            ))}
          <button
            type="button"
            className="tactile-chip chip-sm"
            onClick={handleChooseMeetingFolder}
            disabled={saving}
          >
            <FolderOpenIcon size={13} />
            <span>choose folder</span>
          </button>
          {settings.meetingOutputDir && (
            <button
              type="button"
              className="tactile-chip chip-sm"
              onClick={() =>
                patchSettings({ meetingOutputDir: null }, "meeting output folder reset.")
              }
              disabled={saving}
            >
              reset
            </button>
          )}
        </div>
      </div>

      {diarDownloading && (
        <div className="hairline-progress">
          <div
            className="hairline-progress-fill"
            style={{ transform: `scaleX(${diarDownloading.percent / 100})` }}
          />
        </div>
      )}
    </div>
  );
}
