import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useDialogStore } from "@/stores/useDialogStore";
import { useUiStore } from "@/stores/useUiStore";
import { createTestServices, renderWithProviders } from "@/test/render";
import { DialogHost } from "../DialogHost";
import { ToastHost } from "../ToastHost";

const toast = () => useUiStore.getState().toast?.message;

async function openCollectionDialog(collectionId?: string, services = createTestServices()) {
  const rendered = await renderWithProviders(
    <>
      <DialogHost />
      <ToastHost />
    </>,
    { services },
  );
  act(() => useDialogStore.getState().open({ kind: "collection", collectionId }));
  return rendered;
}

describe("CollectionDialog", () => {
  it("creates, edits and deletes a custom collection", async () => {
    const user = userEvent.setup();
    const { services } = await openCollectionDialog();
    const dialog = await screen.findByRole("dialog", { name: "New collection" });

    await user.type(within(dialog).getByLabelText("Name"), "Audio");
    await user.click(within(dialog).getByRole("button", { name: "play" }));
    await user.click(within(dialog).getByLabelText("Obsidian"));
    await user.click(within(dialog).getByRole("button", { name: "Save" }));

    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(toast()).toBe("Collection created");
    let lib = await services.install.getLibrary();
    const created = lib.collections.find((c) => c.id === "audio");
    expect(created).toMatchObject({ id: "audio", icon: "play", apps: ["obsidian"] });

    act(() => useDialogStore.getState().open({ kind: "collection", collectionId: "audio" }));
    const editDialog = await screen.findByRole("dialog", { name: "Edit collection" });
    await user.click(within(editDialog).getByRole("button", { name: "Delete" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(toast()).toBe("Collection deleted");
    lib = await services.install.getLibrary();
    expect(lib.collections.find((c) => c.id === "audio")).toBeUndefined();
  });
});
