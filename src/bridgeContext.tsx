import { createContext, useContext, useSyncExternalStore, type ReactNode } from "react";
import type { KothaBridge, KothaSnapshot } from "./bridge";

const KothaBridgeContext = createContext<KothaBridge | null>(null);

interface KothaBridgeProviderProps {
  bridge: KothaBridge;
  children: ReactNode;
}

export function KothaBridgeProvider({ bridge, children }: KothaBridgeProviderProps) {
  return <KothaBridgeContext.Provider value={bridge}>{children}</KothaBridgeContext.Provider>;
}

export function useKothaBridge(): KothaBridge {
  const bridge = useContext(KothaBridgeContext);
  if (!bridge) {
    throw new Error("useKothaBridge must be used inside KothaBridgeProvider");
  }
  return bridge;
}

export function useKothaSnapshot(): KothaSnapshot {
  const bridge = useKothaBridge();
  return useSyncExternalStore(bridge.subscribe, bridge.getSnapshot);
}
