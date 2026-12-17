import {
  SELF_UPDATE_CHECK_MS,
  browserCopyToClipboard,
  browserIsOnline,
  browserOnConnectivityChange,
  externalUrl,
} from "../common";
import { ServiceError } from "../errors";
import type { SystemService } from "../contracts";
import type { SelfUpdateCheck } from "../types";
import { delay } from "./runtime";
import type { MockContext } from "./runtime";

// The browser-backed pieces live in ../common: the Tauri adapter uses them too.

export function createMockSystemService(ctx: MockContext): SystemService {
  return {
    today: () => ctx.today,
    isOnline: browserIsOnline,
    onConnectivityChange: browserOnConnectivityChange,
    async checkForAppUpdate(): Promise<SelfUpdateCheck> {
      await delay(SELF_UPDATE_CHECK_MS);
      return { kind: "upToDate" };
    },
    // The demo world is always up to date, so there is never anything to install.
    installAppUpdate: () => ctx.respond(() => undefined),
    openExternal: (url) => ctx.respond(() => void externalUrl(url)),
    copyToClipboard: browserCopyToClipboard,
    setAutostart: () => ctx.respond(() => undefined),
    saveDiagnosticReport: () => ctx.respond(() => `paparats-diagnostic-${ctx.today}.txt`),
    applyRuntimeSettings: (settings) =>
      ctx.respond(() => {
        const proxy = settings.proxy.trim();
        if (proxy) {
          let parsed: URL;
          try {
            parsed = new URL(proxy);
          } catch {
            throw new ServiceError("invalid", "Proxy must be a valid URL");
          }
          if (!["http:", "https:", "socks5:", "socks5h:"].includes(parsed.protocol)) {
            throw new ServiceError("invalid", "Proxy URL must use http://, https:// or socks5://");
          }
        }
      }),
    isMetered: () => ctx.respond(() => false),
    pickFolder: () => ctx.respond(() => null),
    notify: () => ctx.respond(() => undefined),
  };
}
