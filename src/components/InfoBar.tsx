import type { ReactNode } from "react";
import { CheckCircleIcon, DismissIcon, ErrorCircleIcon, InfoCircleIcon } from "./Icons";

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
    <div
      className={`info-bar info-bar-${severity}`}
      role={severity === "error" ? "alert" : "status"}
    >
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
          aria-label="dismiss message"
        >
          <DismissIcon size={14} />
        </button>
      )}
    </div>
  );
}
