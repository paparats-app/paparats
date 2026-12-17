import { useId, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/Button";
import { Modal, ModalIcon } from "@/components/Modal";
import { useSystemActions } from "@/queries";
import { useBusyAction } from "@/screens/shared";
import { useDialogStore } from "@/stores/useDialogStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import { useUiStore } from "@/stores/useUiStore";
import styles from "./ProxyDialog.module.css";

/** Configures an optional HTTP/HTTPS/SOCKS5 proxy for catalog refreshes and downloads. */
export function ProxyDialog() {
  const { t } = useTranslation();
  const inputId = useId();
  const errorId = useId();
  const close = useDialogStore((s) => s.close);
  const settings = useSettingsStore((s) => s.settings);
  const update = useSettingsStore((s) => s.update);
  const notify = useUiStore((s) => s.notify);
  const { applyRuntimeSettings } = useSystemActions();
  const [value, setValue] = useState(settings.proxy);
  const [error, setError] = useState<string | null>(null);
  const [busy, run] = useBusyAction();

  const save = (nextRaw: string) =>
    run(async () => {
      const proxy = nextRaw.trim();
      setError(null);
      try {
        await applyRuntimeSettings({
          keep: settings.keep,
          perUser: settings.perUser,
          shortcuts: settings.shortcuts,
          location: settings.location,
          portable: settings.portable,
          proxy,
        });
      } catch {
        setError(t("settings.proxyInvalid"));
        return;
      }
      await update({ proxy });
      close();
      notify(proxy ? t("settings.proxySaved") : t("settings.proxyCleared"));
    });

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void save(value);
  };

  return (
    <Modal
      open
      onClose={close}
      width={460}
      icon={<ModalIcon name="globe" tone="mint" />}
      title={t("settings.proxyTitle")}
      footer={
        <div className={styles.footer}>
          {settings.proxy && (
            <Button disabled={busy} onClick={() => void save("")}>
              {t("settings.proxyReset")}
            </Button>
          )}
          <div className={styles.actions}>
            <Button onClick={close}>{t("common.cancel")}</Button>
            <Button variant="primary" loading={busy} onClick={() => void save(value)}>
              {t("common.save")}
            </Button>
          </div>
        </div>
      }
    >
      <form onSubmit={onSubmit}>
        <p className={styles.hint}>{t("settings.proxyHint")}</p>
        <label htmlFor={inputId} className={styles.label}>
          {t("settings.proxyLabel")}
        </label>
        <input
          id={inputId}
          type="text"
          className={styles.input}
          value={value}
          placeholder={t("settings.proxyPlaceholder")}
          aria-invalid={error !== null || undefined}
          aria-describedby={error ? errorId : undefined}
          onChange={(e) => {
            setValue(e.target.value);
            if (error) setError(null);
          }}
        />
        {error && (
          <p id={errorId} className={styles.error} role="alert">
            {error}
          </p>
        )}
      </form>
    </Modal>
  );
}
