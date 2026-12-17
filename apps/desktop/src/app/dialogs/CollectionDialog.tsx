import { useId, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "@/components/Button";
import { Icon, type IconName } from "@/components/Icon";
import { Modal, ModalIcon } from "@/components/Modal";
import { pickText } from "@/domain/text";
import { useAppIndex, useLocale } from "@/hooks";
import { useLibrary, useLibraryActions } from "@/queries";
import { useBusyAction } from "@/screens/shared";
import { useDialogStore } from "@/stores/useDialogStore";
import { useLibraryStore } from "@/stores/useLibraryStore";
import { useUiStore } from "@/stores/useUiStore";
import styles from "./CollectionDialog.module.css";

const ICONS: readonly IconName[] = [
  "folder",
  "star",
  "code",
  "play",
  "wrench",
  "sparkles",
  "heart",
  "briefcase",
];

/** Creates or edits a custom user collection in Library. */
export function CollectionDialog({ collectionId }: { collectionId?: string }) {
  const { t } = useTranslation();
  const locale = useLocale();
  const nameId = useId();
  const close = useDialogStore((s) => s.close);
  const library = useLibrary().data;
  const appIndex = useAppIndex();
  const { createCollection, renameCollection, setCollectionApps, deleteCollection } =
    useLibraryActions();
  const closeCollectionView = useLibraryStore((s) => s.closeCollection);
  const openCollectionView = useLibraryStore((s) => s.openCollection);
  const notify = useUiStore((s) => s.notify);
  const [busy, run] = useBusyAction();

  const existing = collectionId
    ? library?.collections.find((c) => c.id === collectionId)
    : undefined;
  const editing = existing !== undefined && existing.id !== "all";

  const [name, setName] = useState(editing ? pickText(existing.label, locale) : "");
  const [icon, setIcon] = useState<string>(editing ? existing.icon : "folder");
  const [selected, setSelected] = useState<string[]>(editing ? (existing.apps ?? []) : []);

  const installedApps = (library?.installed ?? [])
    .map((item) => appIndex.get(item.appId))
    .filter((app): app is NonNullable<typeof app> => app !== undefined);

  const toggleApp = (appId: string) =>
    setSelected((prev) =>
      prev.includes(appId) ? prev.filter((id) => id !== appId) : [...prev, appId],
    );

  const save = () =>
    run(async () => {
      const trimmed = name.trim();
      if (!trimmed) return;
      if (editing) {
        await renameCollection(existing.id, trimmed, icon);
        await setCollectionApps(existing.id, selected);
        close();
        notify(t("library.collectionSaved"));
      } else {
        const updated = await createCollection(trimmed, icon, selected);
        const created = updated.collections.at(-1);
        close();
        if (created) openCollectionView(created.id);
        notify(t("library.collectionCreated"));
      }
    });

  const remove = () =>
    run(async () => {
      if (!editing) return;
      await deleteCollection(existing.id);
      closeCollectionView();
      close();
      notify(t("library.collectionDeleted"));
    });

  const onSubmit = (event: FormEvent) => {
    event.preventDefault();
    void save();
  };

  return (
    <Modal
      open
      onClose={close}
      width={460}
      icon={<ModalIcon name="folder" tone="mint" />}
      title={editing ? t("library.editCollection") : t("library.newCollection")}
      footer={
        <div className={styles.footer}>
          {editing && (
            <Button disabled={busy} onClick={() => void remove()}>
              {t("library.deleteCollection")}
            </Button>
          )}
          <div className={styles.actions}>
            <Button onClick={close}>{t("common.cancel")}</Button>
            <Button
              variant="primary"
              loading={busy}
              disabled={name.trim().length === 0}
              onClick={() => void save()}
            >
              {t("common.save")}
            </Button>
          </div>
        </div>
      }
    >
      <form onSubmit={onSubmit}>
        <label htmlFor={nameId} className={styles.label}>
          {t("library.collectionName")}
        </label>
        <input
          id={nameId}
          type="text"
          className={styles.input}
          value={name}
          placeholder={t("library.collectionPlaceholder")}
          onChange={(e) => setName(e.target.value)}
        />
        <span className={styles.label}>{t("library.collectionIcon")}</span>
        <div className={styles.icons} role="group" aria-label={t("library.collectionIcon")}>
          {ICONS.map((nameIcon) => (
            <button
              key={nameIcon}
              type="button"
              className={styles.iconBtn}
              aria-label={nameIcon}
              aria-pressed={icon === nameIcon}
              onClick={() => setIcon(nameIcon)}
            >
              <Icon name={nameIcon} size={16} strokeWidth={2} />
            </button>
          ))}
        </div>
        <span className={styles.label}>{t("library.collectionApps")}</span>
        <div className={styles.appList}>
          {installedApps.length === 0 ? (
            <p className={styles.empty}>{t("library.emptyLibrary")}</p>
          ) : (
            installedApps.map((app) => (
              <label key={app.id} className={styles.appRow}>
                <input
                  type="checkbox"
                  checked={selected.includes(app.id)}
                  onChange={() => toggleApp(app.id)}
                />
                <span>{app.name}</span>
              </label>
            ))
          )}
        </div>
      </form>
    </Modal>
  );
}
