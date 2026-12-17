import { commands } from "@/bindings";
import type { InstallService } from "../contracts";
import { unwrap, unwrapVoid } from "./result";

export function createTauriInstallService(): InstallService {
  return {
    getLibrary: () => unwrap(commands.installGetLibrary()),
    rescan: () => unwrap(commands.installRescan()),
    setFavorite: (appId, favorite) => unwrap(commands.installSetFavorite(appId, favorite)),
    uninstall: (appId) => unwrap(commands.installUninstall(appId)),
    open: (appId) => unwrapVoid(commands.installOpen(appId)),
    openInstallFolder: (appId) => unwrapVoid(commands.installOpenFolder(appId)),
    createCollection: (name, icon, apps) =>
      unwrap(commands.installCreateCollection(name, icon, apps)),
    renameCollection: (id, name, icon) =>
      unwrap(commands.installRenameCollection(id, name, icon ?? null)),
    deleteCollection: (id) => unwrap(commands.installDeleteCollection(id)),
    setCollectionApps: (id, apps) => unwrap(commands.installSetCollectionApps(id, apps)),
  };
}
