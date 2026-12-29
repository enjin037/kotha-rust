import { useEffect, useState } from "react";
import { formatHotkeyLabel, keyboardEventToShortcutString } from "../utils";

interface ShortcutRecorderProps {
  value: string;
  defaultValue: string;
  ariaLabel: string;
  disabled?: boolean;
  onCommit: (nextShortcut: string) => Promise<void>;
}

export function ShortcutRecorder({
  value,
  defaultValue,
  ariaLabel,
  disabled = false,
  onCommit,
}: ShortcutRecorderProps) {
  const [recording, setRecording] = useState<boolean>(false);
  const [inlineError, setInlineError] = useState<string | null>(null);
  const [busy, setBusy] = useState<boolean>(false);

  useEffect(() => {
    if (!recording) return;

    function handleKeyDown(event: KeyboardEvent) {
      event.preventDefault();
      event.stopPropagation();

      if (event.code === "Escape") {
        setRecording(false);
        setInlineError(null);
        return;
      }

      const next = keyboardEventToShortcutString({
        code: event.code,
        ctrlKey: event.ctrlKey,
        altKey: event.altKey,
        shiftKey: event.shiftKey,
        metaKey: event.metaKey,
      });
      if (!next) return;

      setRecording(false);
      setInlineError(null);
      setBusy(true);
      onCommit(next)
        .catch((err) => {
          setInlineError(String(err).toLowerCase());
        })
        .finally(() => {
          setBusy(false);
        });
    }

    function handleBlur() {
      setRecording(false);
    }

    window.addEventListener("keydown", handleKeyDown, { capture: true });
    window.addEventListener("blur", handleBlur);
    return () => {
      window.removeEventListener("keydown", handleKeyDown, { capture: true });
      window.removeEventListener("blur", handleBlur);
    };
  }, [recording, onCommit]);

  async function handleReset() {
    setInlineError(null);
    setRecording(false);
    setBusy(true);
    try {
      await onCommit(defaultValue);
    } catch (err) {
      setInlineError(String(err).toLowerCase());
    } finally {
      setBusy(false);
    }
  }

  const isDefault = value.trim().toLowerCase() === defaultValue.trim().toLowerCase();

  return (
    <div className="shortcut-recorder-wrap">
      <div className="shortcut-recorder-row">
        <button
          type="button"
          className={`shortcut-recorder-btn ${recording ? "is-recording" : ""}`}
          aria-label={ariaLabel}
          aria-pressed={recording}
          disabled={disabled || busy}
          onClick={() => {
            setInlineError(null);
            setRecording((prev) => !prev);
          }}
          title={recording ? "press any key or combo (esc to cancel)" : "click to record a new shortcut"}
        >
          {recording ? "press keys… (esc to cancel)" : formatHotkeyLabel(value)}
        </button>

        {!isDefault && (
          <button
            type="button"
            className="tactile-chip chip-sm"
            disabled={disabled || busy}
            onClick={handleReset}
            title={`reset to ${formatHotkeyLabel(defaultValue)}`}
          >
            reset
          </button>
        )}
      </div>

      {inlineError && <span className="shortcut-recorder-error">{inlineError}</span>}
    </div>
  );
}
