import { useKothaBridge, useKothaSnapshot } from "../../bridgeContext";
import { ShortcutRecorder } from "../ShortcutRecorder";
import type { SettingsPanelProps } from "./shared";

export function PhoneticKeyboardPanel({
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
          <div className="editorial-row-title">phonetic keyboard</div>
          <div className="editorial-row-desc">
            avro / ridmik · converts on space · backtick <code>`Word</code> keeps english ·{" "}
            <code>shift+backspace</code> reverts · try pechalo →{" "}
            <span lang="bn">প্যাঁচালো</span>
          </div>
        </div>
        <div className="editorial-row-actions">
          <button
            type="button"
            className={`tactile-chip chip-sm ${settings.phoneticKeyboardEnabled ? "is-active" : ""}`}
            onClick={() =>
              patchSettings({
                phoneticKeyboardEnabled: !settings.phoneticKeyboardEnabled,
              })
            }
            disabled={saving}
          >
            phonetic keyboard · {settings.phoneticKeyboardEnabled ? "on" : "off"}
          </button>
        </div>
      </div>

      <div className="editorial-subrow">
        <span className="mono-caption">toggle shortcut</span>
        <ShortcutRecorder
          value={settings.phoneticHotkey}
          defaultValue="Ctrl+Alt+B"
          ariaLabel="record phonetic keyboard shortcut"
          disabled={saving}
          onCommit={async (nextShortcut) => {
            await bridge.patchSettings({ phoneticHotkey: nextShortcut });
            setFeedback(`phonetic shortcut set to ${nextShortcut.toLowerCase()}.`);
          }}
        />
      </div>

      <div className="editorial-subrow">
        <span className="mono-caption">smart typing guards</span>
        <div className="editorial-row-actions">
          <button
            type="button"
            className={`tactile-chip chip-sm ${settings.phoneticPauseInCode ? "is-active" : ""}`}
            onClick={() =>
              patchSettings({ phoneticPauseInCode: !settings.phoneticPauseInCode })
            }
            disabled={saving}
            title="auto-pause phonetic conversion in vs code, cursor, terminals, and ides"
          >
            pause in ides / terminals · {settings.phoneticPauseInCode ? "on" : "off"}
          </button>
          <button
            type="button"
            className={`tactile-chip chip-sm ${settings.phoneticBanglaDigits ? "is-active" : ""}`}
            onClick={() =>
              patchSettings({ phoneticBanglaDigits: !settings.phoneticBanglaDigits })
            }
            disabled={saving}
            title="convert 0-9 to ০-৯ (decimals like 3.14 always stay ascii)"
          >
            bangla digits · {settings.phoneticBanglaDigits ? "on" : "off"}
          </button>
        </div>
      </div>
    </div>
  );
}
