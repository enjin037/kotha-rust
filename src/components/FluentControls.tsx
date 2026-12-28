import type { ReactNode } from "react";
import { CheckCircleIcon, DismissIcon, ErrorCircleIcon, InfoCircleIcon } from "./Icons";

interface ToggleSwitchProps {
  id?: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
  disabled?: boolean;
  label?: string;
  showStateText?: boolean;
}

export function ToggleSwitch({
  id,
  checked,
  onChange,
  disabled = false,
  label,
  showStateText = true,
}: ToggleSwitchProps) {
  return (
    <label className={`fluent-switch-wrap ${disabled ? "disabled" : ""}`}>
      {showStateText && <span className="fluent-switch-state">{checked ? "On" : "Off"}</span>}
      <input
        id={id}
        type="checkbox"
        role="switch"
        className="fluent-switch-input"
        checked={checked}
        disabled={disabled}
        aria-label={label}
        onChange={(e) => onChange(e.target.checked)}
      />
    </label>
  );
}

interface SettingsCardProps {
  icon?: ReactNode;
  title: string;
  description?: ReactNode;
  action?: ReactNode;
  children?: ReactNode;
}

export function SettingsCard({
  icon,
  title,
  description,
  action,
  children,
}: SettingsCardProps) {
  return (
    <div className="settings-card">
      <div className="settings-card-header">
        <div className="settings-card-lead">
          {icon && <span className="settings-card-icon">{icon}</span>}
          <div className="settings-card-text">
            <div className="settings-card-title">{title}</div>
            {description && <div className="settings-card-desc">{description}</div>}
          </div>
        </div>
        {action && <div className="settings-card-action">{action}</div>}
      </div>
      {children && <div className="settings-card-body">{children}</div>}
    </div>
  );
}

interface InfoBarProps {
  severity: "info" | "success" | "error";
  message: ReactNode;
  action?: ReactNode;
  onDismiss?: () => void;
}

export function InfoBar({ severity, message, action, onDismiss }: InfoBarProps) {
  const Icon =
    severity === "error"
      ? ErrorCircleIcon
      : severity === "success"
        ? CheckCircleIcon
        : InfoCircleIcon;

  return (
    <div className={`info-bar info-bar-${severity}`} role={severity === "error" ? "alert" : "status"}>
      <span className="info-bar-icon">
        <Icon size={16} />
      </span>
      <div className="info-bar-message">{message}</div>
      {action && <div className="info-bar-action">{action}</div>}
      {onDismiss && (
        <button
          type="button"
          className="info-bar-dismiss"
          onClick={onDismiss}
          aria-label="Dismiss message"
        >
          <DismissIcon size={14} />
        </button>
      )}
    </div>
  );
}

interface KeycapComboProps {
  combo: string;
}

export function KeycapCombo({ combo }: KeycapComboProps) {
  const parts = combo
    .split("+")
    .map((p) => p.trim())
    .filter(Boolean);

  return (
    <span className="keycap-combo" aria-label={combo}>
      {parts.map((part, idx) => (
        <span key={`${part}-${idx}`} className="keycap-item">
          {idx > 0 && <span className="keycap-plus">+</span>}
          <kbd className="keycap">{part}</kbd>
        </span>
      ))}
    </span>
  );
}
