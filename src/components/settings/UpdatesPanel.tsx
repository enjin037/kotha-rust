import { useState } from "react";
import pkg from "../../../package.json";
import { useKothaBridge, useKothaSnapshot } from "../../bridgeContext";
import type { UpdateCheckResult } from "../../types";
import { formatMb } from "../../utils";
import type { SettingsPanelProps } from "./shared";

export function UpdatesPanel({ setFeedback, setError }: SettingsPanelProps) {
  const bridge = useKothaBridge();
  const { updateDownloading } = useKothaSnapshot();
  const [checkingUpdate, setCheckingUpdate] = useState<boolean>(false);
  const [updateResult, setUpdateResult] = useState<UpdateCheckResult | null>(null);

  async function handleCheckForUpdates() {
    setCheckingUpdate(true);
    setError(null);
    setFeedback(null);
    try {
      const res = await bridge.checkForUpdates();
      setUpdateResult(res);
      if (!res.updateAvailable) {
        setFeedback(`kotha v${res.currentVersion.toLowerCase()} is up to date.`);
      }
    } catch (err) {
      setError(String(err).toLowerCase());
    } finally {
      setCheckingUpdate(false);
    }
  }

  async function handleDownloadAndInstallUpdate() {
    if (!updateResult?.downloadUrl || !updateResult.assetName) return;
    setError(null);
    setFeedback(null);
    try {
      await bridge.downloadAndLaunchUpdate(
        updateResult.downloadUrl,
        updateResult.assetName,
        updateResult.assetSizeBytes,
      );
      setFeedback("installer launched — follow the windows setup prompt to finish updating.");
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  return (
    <div className="editorial-row">
      <div className="editorial-row-main">
        <div>
          <div className="editorial-row-title">updates</div>
          <div className="editorial-row-desc">
            check github releases for newer windows installers — 1-click download and launch.
          </div>
        </div>
        <div className="editorial-row-actions">
          <span className="mono-chip mono-chip-sm">v{pkg.version.toLowerCase()}</span>
          {updateResult && (
            <span
              className={`accent-tag ${updateResult.updateAvailable ? "tag-lilac" : "tag-muted"}`}
            >
              {updateResult.updateAvailable
                ? `v${updateResult.latestVersion.toLowerCase()} available`
                : "up to date"}
            </span>
          )}
          <button
            type="button"
            className="tactile-chip chip-sm"
            onClick={handleCheckForUpdates}
            disabled={checkingUpdate || Boolean(updateDownloading)}
          >
            {checkingUpdate ? "checking…" : "check for updates"}
          </button>
          {updateResult?.updateAvailable &&
            updateResult.downloadUrl &&
            updateResult.assetName && (
              <button
                type="button"
                className="cta-pill cta-pill-primary cta-pill-sm"
                onClick={handleDownloadAndInstallUpdate}
                disabled={Boolean(updateDownloading)}
              >
                {updateDownloading ? "downloading…" : "download & install"}
              </button>
            )}
        </div>
      </div>

      {updateDownloading && (
        <div className="inline-disclosure-col">
          <div className="editorial-subrow">
            <span className="mono-caption">{updateDownloading.filename.toLowerCase()}</span>
            <span className="mono-caption">
              {formatMb(updateDownloading.downloadedBytes)}
              {updateDownloading.totalBytes
                ? ` / ${formatMb(updateDownloading.totalBytes)}`
                : ""}
              {updateDownloading.percent !== null ? ` (${updateDownloading.percent}%)` : ""}
            </span>
          </div>
          <div
            className={`hairline-progress ${
              updateDownloading.percent === null ? "is-indeterminate" : ""
            }`}
          >
            <div
              className="hairline-progress-fill"
              style={
                updateDownloading.percent !== null
                  ? { transform: `scaleX(${updateDownloading.percent / 100})` }
                  : undefined
              }
            />
          </div>
        </div>
      )}
    </div>
  );
}
