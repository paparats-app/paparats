import { useTranslation } from "react-i18next";
import { Button } from "@/components/Button";
import { Modal, ModalIcon } from "@/components/Modal";
import { useAppIndex, useChannelContext } from "@/hooks";
import { useChannelActions, useLibrary } from "@/queries";
import { useBusyAction } from "@/screens/shared";
import { useServices } from "@/services/registry";
import type { AppId, ChannelId } from "@/services/types";
import { useDialogStore } from "@/stores/useDialogStore";
import { useDownloadsStore } from "@/stores/useDownloadsStore";
import { useUiStore } from "@/stores/useUiStore";

/**
 * Explicit consent before installing an unsigned binary from a third-party community channel.
 * Approving pins the current synced version + SHA-256 in the core and retries the install.
 */
export function ConfirmUnsignedDialog({
  appId,
  channelId,
}: {
  appId: AppId;
  channelId: ChannelId;
}) {
  const { t } = useTranslation();
  const close = useDialogStore((s) => s.close);
  const app = useAppIndex().get(appId);
  const channel = useChannelContext().byId[channelId];
  const { approveUnsigned } = useChannelActions();
  const { downloads } = useServices();
  const installed = useLibrary().data?.installed.some((item) => item.appId === appId) ?? false;
  const clearError = useDownloadsStore((s) => s.clearError);
  const notify = useUiStore((s) => s.notify);
  const [busy, run] = useBusyAction();

  if (!app || !channel) return null;

  const confirm = () =>
    run(async () => {
      try {
        await approveUnsigned(app.id, channel.id);
        clearError(app.id);
        close();
        await downloads.enqueue([
          {
            appId: app.id,
            version: app.version,
            sizeMb: app.sizeMb,
            kind: installed ? "update" : "install",
          },
        ]);
      } catch {
        close();
        notify(t("common.downloadErrors.unsigned", { app: app.name }));
      }
    });

  return (
    <Modal
      open
      onClose={close}
      width={460}
      icon={<ModalIcon name="triangle-alert" tone="warn" />}
      title={t("app.confirmUnsignedTitle", { app: app.name })}
      footer={
        <>
          <Button onClick={close}>{t("common.cancel")}</Button>
          <Button variant="primary" loading={busy} onClick={() => void confirm()}>
            {t("app.confirmUnsignedAction")}
          </Button>
        </>
      }
    >
      <p>{t("app.confirmUnsignedBody", { app: app.name, channel: channel.name })}</p>
    </Modal>
  );
}
