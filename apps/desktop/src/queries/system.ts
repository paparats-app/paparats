import { useMemo } from "react";
import { useServices } from "@/services/registry";
import type { RuntimeSettings, SelfUpdateCheck } from "@/services/types";

/** SystemService actions for screens (nothing to cache: each call is a one-off). */
export interface SystemActions {
  /** Settings › About › Check for updates (the Paparats client itself). */
  checkForAppUpdate(): Promise<SelfUpdateCheck>;
  /** Settings › About › Install version … (after a check found one). */
  installAppUpdate(): Promise<void>;
  /** Opens an `https:` / `mailto:` address in the default browser. */
  openExternal(url: string): Promise<void>;
  copyToClipboard(text: string): Promise<void>;
  /** Start on Windows login. */
  setAutostart(enabled: boolean): Promise<void>;
  /** Saves a redacted local diagnostic report and returns its path. */
  saveDiagnosticReport(): Promise<string>;
  /** Applies runtime settings (keep downloads, install target, custom folder, proxy) live in the core. */
  applyRuntimeSettings(settings: RuntimeSettings): Promise<void>;
  /** Opens the native folder picker (`null` when cancelled). */
  pickFolder(initial?: string): Promise<string | null>;
}

export function useSystemActions(): SystemActions {
  const { system } = useServices();
  return useMemo(
    () => ({
      checkForAppUpdate: () => system.checkForAppUpdate(),
      installAppUpdate: () => system.installAppUpdate(),
      openExternal: (url) => system.openExternal(url),
      copyToClipboard: (text) => system.copyToClipboard(text),
      setAutostart: (enabled) => system.setAutostart(enabled),
      saveDiagnosticReport: () => system.saveDiagnosticReport(),
      applyRuntimeSettings: (settings) => system.applyRuntimeSettings(settings),
      pickFolder: (initial) => system.pickFolder(initial),
    }),
    [system],
  );
}

/** SettingsService actions beyond the settings themselves (those live in `useSettingsStore`). */
export interface SettingsActions {
  /** Settings › Privacy › Search history › Clear. */
  clearSearchHistory(): Promise<void>;
}

export function useSettingsActions(): SettingsActions {
  const { settings } = useServices();
  return useMemo(() => ({ clearSearchHistory: () => settings.clearSearchHistory() }), [settings]);
}
