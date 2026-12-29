import { useEffect, useState } from "react";
import { useKothaBridge, useKothaSnapshot } from "../../bridgeContext";
import { BODY_FONT_PRESETS } from "../../utils";
import type { SettingsPanelProps } from "./shared";

export function AppearanceSystemPanel({
  saving,
  setError,
  patchSettings,
}: SettingsPanelProps) {
  const bridge = useKothaBridge();
  const { settings, inputDevices } = useKothaSnapshot();
  const [customFontInput, setCustomFontInput] = useState<string>(settings.customBodyFont ?? "");

  useEffect(() => {
    setCustomFontInput(settings.customBodyFont ?? "");
  }, [settings.customBodyFont]);

  async function handleRefreshInputDevices() {
    try {
      await bridge.refreshInputDevices();
    } catch (err) {
      setError(String(err).toLowerCase());
    }
  }

  async function handleSaveCustomFont(event: React.FormEvent) {
    event.preventDefault();
    const trimmed = customFontInput.trim();
    await patchSettings(
      { customBodyFont: trimmed ? trimmed : null },
      trimmed ? `custom body font set to '${trimmed.toLowerCase()}'.` : "custom body font cleared.",
    );
  }

  return (
    <div className="editorial-row">
      <div className="editorial-row-main">
        <div>
          <div className="editorial-row-title">appearance &amp; system</div>
          <div className="editorial-row-desc">
            body font preset (logos, hero quotes &amp; dock stay locked), microphone device, and
            windows login startup.
          </div>
        </div>
        <div className="editorial-row-actions">
          <button
            type="button"
            className={`tactile-chip chip-sm ${settings.launchOnLogin ? "is-active" : ""}`}
            onClick={() =>
              patchSettings(
                { launchOnLogin: !settings.launchOnLogin },
                !settings.launchOnLogin
                  ? "kotha will launch minimized to the tray on windows login."
                  : "removed kotha from windows login startup.",
              )
            }
            disabled={saving}
          >
            launch on login · {settings.launchOnLogin ? "on" : "off"}
          </button>
        </div>
      </div>

      <div className="editorial-subrow">
        <span className="mono-caption">body font</span>
        <div className="editorial-row-actions" role="radiogroup" aria-label="body font preset">
          {BODY_FONT_PRESETS.map((preset) => {
            const isActive = settings.bodyFontPreset === preset.id;
            return (
              <button
                key={preset.id}
                type="button"
                role="radio"
                aria-checked={isActive}
                className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                onClick={() => patchSettings({ bodyFontPreset: preset.id })}
                disabled={saving}
              >
                {preset.label}
              </button>
            );
          })}
        </div>
      </div>

      <form className="inline-disclosure" onSubmit={handleSaveCustomFont}>
        <input
          type="text"
          className="editorial-input"
          value={customFontInput}
          onChange={(e) => setCustomFontInput(e.target.value)}
          placeholder="optional installed windows font (e.g. inter, segoe ui)…"
          aria-label="custom windows body font"
        />
        <button type="submit" className="tactile-chip chip-sm" disabled={saving}>
          apply font
        </button>
        {settings.customBodyFont && (
          <button
            type="button"
            className="tactile-chip chip-sm"
            onClick={() => {
              setCustomFontInput("");
              patchSettings({ customBodyFont: null }, "custom body font cleared.");
            }}
            disabled={saving}
          >
            clear
          </button>
        )}
      </form>

      <div className="editorial-subrow">
        <span className="mono-caption">microphone</span>
        <div className="editorial-row-actions">
          <select
            className="editorial-select"
            aria-label="microphone input device"
            value={settings.inputDeviceName ?? ""}
            onChange={(e) =>
              patchSettings({
                inputDeviceName: e.target.value ? e.target.value : null,
              })
            }
            disabled={saving}
          >
            <option value="">system default microphone</option>
            {settings.inputDeviceName && !inputDevices.includes(settings.inputDeviceName) && (
              <option value={settings.inputDeviceName}>
                {settings.inputDeviceName} (unplugged · falls back to default)
              </option>
            )}
            {inputDevices.map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>
          <button
            type="button"
            className="tactile-chip chip-sm"
            onClick={handleRefreshInputDevices}
            disabled={saving}
          >
            refresh
          </button>
        </div>
      </div>
    </div>
  );
}
