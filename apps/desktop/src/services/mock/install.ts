import { ServiceError } from "../errors";
import type { InstallService } from "../contracts";
import type { MockContext } from "./runtime";
import type { MockWorld } from "./world";

function slugFor(name: string): string {
  const base = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "");
  return !base || base === "all" ? "collection" : base;
}

export function createMockInstallService(world: MockWorld, ctx: MockContext): InstallService {
  const library = world.library;
  return {
    getLibrary: () => ctx.respond(() => library),
    rescan: () => ctx.respond(() => library),

    setFavorite: (appId, favorite) =>
      ctx.respond(() => {
        const has = library.favorites.includes(appId);
        if (favorite && !has) library.favorites.push(appId);
        if (!favorite && has) library.favorites = library.favorites.filter((id) => id !== appId);
        return library;
      }),

    // Favorites survive an uninstall (the prototype only hides the app from the inventory).
    uninstall: (appId) =>
      ctx.respond(() => {
        library.installed = library.installed.filter((app) => app.appId !== appId);
        return library;
      }),

    open: () => ctx.respond(() => undefined),
    openInstallFolder: () => ctx.respond(() => undefined),
    createCollection: (name, icon, apps) =>
      ctx.respond(() => {
        const trimmed = name.trim();
        if (!trimmed) throw new ServiceError("invalid", "Collection name is required");
        const base = slugFor(trimmed);
        let id = base;
        let n = 2;
        while (library.collections.some((c) => c.id === id)) {
          id = `${base}-${n++}`;
        }
        library.collections.push({
          id,
          icon: icon.trim() || "folder",
          label: trimmed,
          apps: [...new Set(apps)],
        });
        return library;
      }),
    renameCollection: (id, name, icon) =>
      ctx.respond(() => {
        const trimmed = name.trim();
        if (id === "all" || !trimmed)
          throw new ServiceError("invalid", "Invalid collection rename");
        const found = library.collections.find((c) => c.id === id);
        if (!found) throw new ServiceError("notFound", `collection ${id}`);
        found.label = trimmed;
        if (icon?.trim()) found.icon = icon.trim();
        return library;
      }),
    deleteCollection: (id) =>
      ctx.respond(() => {
        if (id === "all") throw new ServiceError("invalid", "Cannot delete All apps");
        library.collections = library.collections.filter((c) => c.id !== id);
        return library;
      }),
    setCollectionApps: (id, apps) =>
      ctx.respond(() => {
        if (id === "all") throw new ServiceError("invalid", "Cannot edit All apps");
        const found = library.collections.find((c) => c.id === id);
        if (!found) throw new ServiceError("notFound", `collection ${id}`);
        found.apps = [...new Set(apps)];
        return library;
      }),
  };
}
