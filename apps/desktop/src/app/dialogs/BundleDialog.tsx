import { useMemo, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/Button";
import { Modal, ModalIcon } from "@/components/Modal";
import { useVisibleApps } from "@/hooks";
import { useLibrary, useSystemActions } from "@/queries";
import { useDialogStore } from "@/stores/useDialogStore";
import { useDownloadsStore } from "@/stores/useDownloadsStore";
import { useUiStore } from "@/stores/useUiStore";
import styles from "./BundleDialog.module.css";

interface AppBundle {
  format: "paparats-bundle-v1";
  apps: string[];
  favorites: string[];
}

function parseBundle(text: string): { apps: string[] } | null {
  const trimmed = text.trim();
  if (!trimmed) return null;
  try {
    const parsed: unknown = JSON.parse(trimmed);
    if (typeof parsed !== "object" || parsed === null || !("apps" in parsed)) return null;
    const rawApps = (parsed as { apps: unknown }).apps;
    if (!Array.isArray(rawApps) || !rawApps.every((id) => typeof id === "string")) return null;
    return { apps: [...new Set(rawApps)] };
  } catch {
    return null;
  }
}

/** Exports installed catalog apps as portable JSON or imports a bundle to install missing apps. */
export function BundleDialog() {
  const { t } = useTranslation();
  const close = useDialogStore((s) => s.close);
  const library = useLibrary().data;
  const visibleApps = useVisibleApps();
  const { copyToClipboard } = useSystemActions();
  const enqueue = useDownloadsStore((s) => s.enqueue);
  const notify = useUiStore((s) => s.notify);

  const [mode, setMode] = useState<"export" | "import">("export");
  const [importText, setImportText] = useState("");

  const exportedJson = useMemo(() => {
    const bundle: AppBundle = {
      format: "paparats-bundle-v1",
      apps: (library?.installed ?? []).map((item) => item.appId),
      favorites: library?.favorites ?? [],
    };
    return JSON.stringify(bundle, null, 2);
  }, [library]);

  const installedSet = useMemo(
    () => new Set((library?.installed ?? []).map((i) => i.appId)),
    [library],
  );
  const byId = useMemo(() => new Map(visibleApps.map((a) => [a.id, a])), [visibleApps]);

  const parsed = useMemo(() => parseBundle(importText), [importText]);
  const missingApps = useMemo(() => {
    if (!parsed) return [];
    return parsed.apps
      .filter((id) => !installedSet.has(id))
      .map((id) => byId.get(id))
      .filter((app): app is NonNullable<typeof app> => app !== undefined);
  }, [parsed, installedSet, byId]);

  const copyExport = () => {
    copyToClipboard(exportedJson)
      .then(() => notify(t("library.bundleCopied")))
      .catch(() => undefined);
  };

  const installMissing = () => {
    if (missingApps.length === 0) return;
    void enqueue(
      missingApps.map((app) => ({
        appId: app.id,
        version: app.version,
        sizeMb: app.sizeMb,
        kind: "install" as const,
      })),
    );
    close();
    notify(t("library.bundleQueued", { count: missingApps.length }));
  };

  const invalid = importText.trim().length > 0 && parsed === null;

  return (
    <Modal
      open
      onClose={close}
      width={480}
      icon={<ModalIcon name="package" tone="mint" />}
      title={t("library.bundleTitle")}
      footer={
        <div className={styles.footer}>
          <Button onClick={close}>{t("common.cancel")}</Button>
          {mode === "export" ? (
            <Button variant="primary" onClick={copyExport}>
              {t("library.bundleCopy")}
            </Button>
          ) : (
            <Button variant="primary" disabled={missingApps.length === 0} onClick={installMissing}>
              {t("library.bundleInstall", { count: missingApps.length })}
            </Button>
          )}
        </div>
      }
    >
      <p className={styles.hint}>{t("library.bundleHint")}</p>
      <div className={styles.tabs} role="tablist" aria-label={t("library.bundleTitle")}>
        <button
          type="button"
          role="tab"
          aria-selected={mode === "export"}
          className={styles.tab}
          onClick={() => setMode("export")}
        >
          {t("library.bundleExport")}
        </button>
        <button
          type="button"
          role="tab"
          aria-selected={mode === "import"}
          className={styles.tab}
          onClick={() => setMode("import")}
        >
          {t("library.bundleImport")}
        </button>
      </div>

      {mode === "export" ? (
        <textarea
          className={styles.textarea}
          readOnly
          aria-label={t("library.bundleExport")}
          value={exportedJson}
        />
      ) : (
        <>
          <textarea
            className={styles.textarea}
            aria-label={t("library.bundleImport")}
            placeholder={t("library.bundlePlaceholder")}
            value={importText}
            onChange={(e) => setImportText(e.target.value)}
          />
          {invalid && (
            <p className={styles.error} role="alert">
              {t("library.bundleInvalid")}
            </p>
          )}
          {parsed && (
            <p className={styles.summary}>
              {t("library.bundleSummary", {
                total: parsed.apps.length,
                missing: missingApps.length,
              })}
            </p>
          )}
        </>
      )}
    </Modal>
  );
}
