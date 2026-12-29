import { useKothaBridge, useKothaSnapshot } from "../../bridgeContext";
import { ShortcutRecorder } from "../ShortcutRecorder";
import type { SettingsPanelProps } from "./shared";

const TRIGGER_MODE_OPTIONS: Array<{ value: "toggle" | "holdToTalk"; label: string; hint: string }> = [
  {
    value: "toggle",
    label: "toggle",
    hint: "press once to start listening, press again to stop & paste",
  },
  {
    value: "holdToTalk",
    label: "hold to talk",
    hint: "hold your dictation key to speak, release to stop & paste",
  },
];

export function DeliveryShortcutsPanel({
  saving,
  setFeedback,
  patchSettings,
}: SettingsPanelProps) {
  const bridge = useKothaBridge();
  const { settings } = useKothaSnapshot();

  return (
    <div className="editorial-row">
      <div className="editorial-row-main">
        <div>
          <div className="editorial-row-title">delivery, trigger &amp; shortcut</div>
          <div className="editorial-row-desc">
            modifier-safe ctrl+v delivery (never clobbers images/files), press esc while listening
            to cancel cleanly.
          </div>
        </div>
        <div className="editorial-row-actions">
          <button
            type="button"
            className={`tactile-chip chip-sm ${settings.autoPaste ? "is-active" : ""}`}
            onClick={() => patchSettings({ autoPaste: !settings.autoPaste })}
            disabled={saving}
          >
            auto-paste · {settings.autoPaste ? "on" : "off"}
          </button>
          <button
            type="button"
            className={`tactile-chip chip-sm ${settings.restoreClipboard ? "is-active" : ""}`}
            onClick={() => patchSettings({ restoreClipboard: !settings.restoreClipboard })}
            disabled={saving || !settings.autoPaste}
          >
            restore clipboard · {settings.restoreClipboard ? "on" : "off"}
          </button>
        </div>
      </div>

      <div className="editorial-subrow">
        <span className="mono-caption">dictation shortcut</span>
        <ShortcutRecorder
          value={settings.hotkey}
          defaultValue="Ctrl+Alt+Space"
          ariaLabel="record dictation shortcut"
          disabled={saving}
          onCommit={async (nextShortcut) => {
            await bridge.patchSettings({ hotkey: nextShortcut });
            setFeedback(`dictation shortcut set to ${nextShortcut.toLowerCase()}.`);
          }}
        />
      </div>

      <div className="editorial-subrow">
        <span className="mono-caption">trigger mode</span>
        <div className="editorial-row-actions" role="radiogroup" aria-label="trigger mode">
          {TRIGGER_MODE_OPTIONS.map((opt) => {
            const isActive = settings.triggerMode === opt.value;
            return (
              <button
                key={opt.value}
                type="button"
                role="radio"
                aria-checked={isActive}
                className={`tactile-chip chip-sm ${isActive ? "is-active" : ""}`}
                onClick={() => patchSettings({ triggerMode: opt.value })}
                disabled={saving}
                title={opt.hint}
              >
                {opt.label}
              </button>
            );
          })}
          <span className="chip-divider" aria-hidden="true" />
          <button
            type="button"
            className={`tactile-chip chip-sm ${
              settings.autoStopOnPause && settings.triggerMode === "toggle" ? "is-active" : ""
            }`}
            onClick={() => patchSettings({ autoStopOnPause: !settings.autoStopOnPause })}
            disabled={saving || settings.triggerMode === "holdToTalk"}
            title={
              settings.triggerMode === "holdToTalk"
                ? "suppressed while hold to talk is active"
                : "automatically stop & paste after 3 seconds of silence following speech"
            }
          >
            auto-stop on pause (3s) · {settings.autoStopOnPause ? "on" : "off"}
          </button>
        </div>
      </div>
    </div>
  );
}
