import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { KothaBridge, type IpcTransport, type WindowAction } from "./bridge";

export class TauriTransport implements IpcTransport {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T> {
    return invoke<T>(command, args);
  }

  listen<T>(event: string, handler: (payload: T) => void): Promise<() => void> {
    return listen<T>(event, (evt) => handler(evt.payload));
  }

  async windowAction(action: WindowAction): Promise<void> {
    try {
      const win = getCurrentWindow();
      if (action === "minimize") await win.minimize();
      else if (action === "maximize") await win.toggleMaximize();
      else await win.hide();
    } catch {
      // Browser preview outside Tauri
    }
  }
}

export function createTauriBridge(): KothaBridge {
  return new KothaBridge(new TauriTransport());
}
