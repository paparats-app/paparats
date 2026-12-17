// Mounted once by the app providers: keeps `useDownloadsStore` in sync with DownloadService and
// the service in sync with "Parallel downloads" and connectivity.
import { useEffect, useRef } from "react";
import { useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { recordInstalled } from "@/domain/apps";
import { useOffline } from "@/hooks/useOffline";
import { queryKeys } from "@/queries";
import { useServices } from "@/services";
import type { Catalog, Library } from "@/services/types";
import { useDownloadsStore } from "./useDownloadsStore";
import { useSettingsStore } from "./useSettingsStore";
import { useUiStore } from "./useUiStore";

export function useDownloadsBridge(): void {
  const { downloads, install, system } = useServices();
  const queryClient = useQueryClient();
  const { t } = useTranslation();
  const settings = useSettingsStore((s) => s.settings);
  const parallel = settings.parallel;
  const { keep, perUser, shortcuts, location, portable, proxy } = settings;
  const hydrated = useSettingsStore((s) => s.hydrated);
  const offline = useOffline();

  // The event handler outlives renders; read the current language and settings through refs.
  const tRef = useRef(t);
  const settingsRef = useRef(settings);
  useEffect(() => {
    tRef.current = t;
  }, [t]);
  useEffect(() => {
    settingsRef.current = settings;
  }, [settings]);

  useEffect(() => {
    let alive = true;
    const store = useDownloadsStore.getState;
    const appName = (appId: string) =>
      queryClient.getQueryData<Catalog>(queryKeys.catalog)?.apps.find((a) => a.id === appId)
        ?.name ?? appId;

    const unsubscribe = downloads.subscribe((event) => {
      // Record an install in the cached library before the item leaves the queue, so no render
      // sees the app as neither downloading nor installed ("Get" flashing until the refetch).
      if (event.type === "state" && event.payload.phase.kind === "installed") {
        const entry = {
          appId: event.payload.appId,
          version: event.payload.phase.version,
          lastUsed: system.today(),
        };
        queryClient.setQueryData<Library>(queryKeys.library, (library) =>
          library ? recordInstalled(library, entry) : library,
        );
      }
      const outcome = store().applyEvent(event);
      if (outcome.unknown) void store().refresh();
      if (outcome.installed) {
        const installedId = outcome.installed.appId;
        const name = appName(installedId);
        void queryClient.invalidateQueries({ queryKey: queryKeys.library });
        void queryClient.invalidateQueries({ queryKey: queryKeys.account });
        if (outcome.installed.restartRequired) {
          useUiStore.getState().notify(tRef.current("common.restartRequired", { app: name }));
        }
        const currentSettings = settingsRef.current;
        // Open apps after install: launch a freshly installed app when installed individually.
        if (
          !outcome.installed.update &&
          !outcome.installed.restartRequired &&
          store().batch === null &&
          currentSettings.openAfter
        ) {
          install.open(installedId).catch(() => undefined);
        }
        // Native Windows toast when an app update finishes installing.
        if (outcome.installed.update && currentSettings.nUpdates) {
          const version =
            event.type === "state" && event.payload.phase.kind === "installed"
              ? event.payload.phase.version
              : "";
          system
            .notify(
              tRef.current("updates.updatedToastTitle"),
              tRef.current("updates.updatedToastBody", { app: name, version }),
              currentSettings.nSound,
            )
            .catch(() => undefined);
        }
      }
      if (outcome.failed) {
        useUiStore.getState().notify(
          tRef.current(`common.downloadErrors.${outcome.failed.code}`, {
            app: appName(outcome.failed.appId),
          }),
        );
      }
      if (outcome.batchFinished) useUiStore.getState().notify(tRef.current("updates.allUpdated"));
    });
    downloads.getSnapshot().then(
      (snapshot) => {
        if (alive) store().applySnapshot(snapshot);
      },
      () => undefined,
    );
    return () => {
      alive = false;
      unsubscribe();
    };
  }, [downloads, install, system, queryClient]);

  // The service starts with the persisted value; follow changes once settings are loaded.
  useEffect(() => {
    if (hydrated) downloads.setConcurrency(parallel).catch(() => undefined);
  }, [downloads, parallel, hydrated]);

  useEffect(() => {
    if (!hydrated) return;
    system
      .applyRuntimeSettings({ keep, perUser, shortcuts, location, portable, proxy })
      .catch(() => undefined);
  }, [system, hydrated, keep, perUser, shortcuts, location, portable, proxy]);

  useEffect(() => {
    downloads.setOnline(!offline).catch(() => undefined);
  }, [downloads, offline]);
}
