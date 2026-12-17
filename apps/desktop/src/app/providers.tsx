// Context for the whole UI: TanStack Query, the service set, i18next, plus the app-wide effects
// that must run exactly once (download events, document settings, the native shell, "Back online").
import { useEffect, useRef, type ReactNode } from "react";
import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { I18nextProvider, useTranslation } from "react-i18next";
import { useOffline } from "@/hooks/useOffline";
import { i18n } from "@/i18n";
import { ServicesProvider, useServices, type Services } from "@/services";
import type { UpdateSchedule } from "@/services/types";
import { useDownloadsBridge } from "@/stores/useDownloadsBridge";
import { useSettingsStore } from "@/stores/useSettingsStore";
import { useUiStore } from "@/stores/useUiStore";
import { useDocumentSettings } from "./documentSettings";
import { useNativeShell } from "./useNativeShell";

export interface AppProvidersProps {
  services: Services;
  queryClient: QueryClient;
  children?: ReactNode;
}

export function AppProviders({ services, queryClient, children }: AppProvidersProps) {
  return (
    <QueryClientProvider client={queryClient}>
      <ServicesProvider services={services}>
        <I18nextProvider i18n={i18n}>
          <AppEffects />
          {children}
        </I18nextProvider>
      </ServicesProvider>
    </QueryClientProvider>
  );
}

function AppEffects() {
  useDownloadsBridge();
  useDocumentSettings();
  useNativeShell();
  useBackOnlineToast();
  useClientUpdateCheck();
  return null;
}

const CLIENT_CHECK_INITIAL_MS = 60_000;
const SCHEDULE_MS: Record<UpdateSchedule, number> = {
  hourly: 60 * 60 * 1000,
  daily: 24 * 60 * 60 * 1000,
  weekly: 7 * 24 * 60 * 60 * 1000,
};

/** Periodically checks for a newer Paparats client version on the user's update schedule. */
function useClientUpdateCheck(): void {
  const { system } = useServices();
  const offline = useOffline();
  const schedule = useSettingsStore((s) => s.settings.schedule);
  const notifiedVersion = useRef<string | null>(null);

  useEffect(() => {
    if (offline) return;
    let alive = true;
    const runCheck = () => {
      system
        .checkForAppUpdate()
        .then((result) => {
          if (!alive) return;
          if (result.kind === "available") {
            useUiStore.getState().setClientUpdateVersion(result.version);
            const { notifyReady, nSound } = useSettingsStore.getState().settings;
            if (notifyReady && notifiedVersion.current !== result.version) {
              notifiedVersion.current = result.version;
              system
                .notify(
                  i18n.t("about.updateReadyTitle"),
                  i18n.t("about.updateReadyBody", { version: result.version }),
                  nSound,
                )
                .catch(() => undefined);
            }
          } else {
            useUiStore.getState().setClientUpdateVersion(null);
          }
        })
        .catch(() => undefined);
    };
    let intervalId: ReturnType<typeof setInterval> | undefined;
    const startId = setTimeout(() => {
      runCheck();
      intervalId = setInterval(runCheck, SCHEDULE_MS[schedule]);
    }, CLIENT_CHECK_INITIAL_MS);
    return () => {
      alive = false;
      clearTimeout(startId);
      if (intervalId !== undefined) clearInterval(intervalId);
    };
  }, [system, offline, schedule]);
}

/** "Back online" toast when connectivity (real or simulated) returns. */
function useBackOnlineToast(): void {
  const offline = useOffline();
  const { t } = useTranslation();
  const wasOffline = useRef(offline);
  useEffect(() => {
    if (wasOffline.current && !offline) useUiStore.getState().notify(t("common.backOnline"));
    wasOffline.current = offline;
  }, [offline, t]);
}
