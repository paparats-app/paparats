import { useTranslation } from "react-i18next";
import { Button } from "@/components/Button";
import { Modal, ModalIcon } from "@/components/Modal";
import { useAppIndex } from "@/hooks";
import { useLibraryActions } from "@/queries";
import { useBusyAction } from "@/screens/shared";
import type { AppId } from "@/services/types";
import { useDialogStore } from "@/stores/useDialogStore";
import { useDownloadsStore } from "@/stores/useDownloadsStore";
import { useUiStore } from "@/stores/useUiStore";

/** Confirmation before removing a real-catalog app through Windows' or the app's uninstaller. */
export function ConfirmUninstallDialog({ appId }: { appId: AppId }) {
  const { t } = useTranslation();
  const close = useDialogStore((s) => s.close);
  const app = useAppIndex().get(appId);
  const { uninstall } = useLibraryActions();
  const clearJustUpdated = useDownloadsStore((s) => s.clearJustUpdated);
  const notify = useUiStore((s) => s.notify);
  const [busy, run] = useBusyAction();

  if (!app) return null;

  const confirm = () =>
    run(async () => {
      try {
        await uninstall(app.id);
        clearJustUpdated(app.id);
        close();
        notify(t("common.uninstalled", { app: app.name }));
      } catch {
        close();
        notify(t("library.uninstallFailed", { app: app.name }));
      }
    });

  return (
    <Modal
      open
      onClose={close}
      width={440}
      icon={<ModalIcon name="trash" tone="warn" />}
      title={t("library.confirmUninstallTitle", { app: app.name })}
      footer={
        <>
          <Button onClick={close}>{t("common.cancel")}</Button>
          <Button variant="primary" loading={busy} onClick={() => void confirm()}>
            {t("library.uninstall")}
          </Button>
        </>
      }
    >
      <p>{t("library.confirmUninstallBody", { app: app.name })}</p>
    </Modal>
  );
}
