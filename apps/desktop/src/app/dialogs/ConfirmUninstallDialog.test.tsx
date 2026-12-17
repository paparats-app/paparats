import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { vi } from "vitest";
import { ServiceError } from "@/services";
import { useDialogStore } from "@/stores/useDialogStore";
import { useUiStore } from "@/stores/useUiStore";
import { createTestServices, renderWithProviders } from "@/test/render";
import { DialogHost } from "../DialogHost";
import { ToastHost } from "../ToastHost";

const toast = () => useUiStore.getState().toast?.message;

async function openConfirm(appId: string, services = createTestServices()) {
  const rendered = await renderWithProviders(
    <>
      <DialogHost />
      <ToastHost />
    </>,
    { services },
  );
  act(() => useDialogStore.getState().open({ kind: "confirmUninstall", appId }));
  return rendered;
}

describe("ConfirmUninstallDialog", () => {
  it("uninstalls the app and shows a confirmation toast", async () => {
    const user = userEvent.setup();
    const { services } = await openConfirm("obsidian");
    const dialog = await screen.findByRole("dialog", { name: "Uninstall Obsidian?" });
    await user.click(within(dialog).getByRole("button", { name: "Uninstall" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(toast()).toBe("Obsidian uninstalled");
    const library = await services.install.getLibrary();
    expect(library.installed.find((item) => item.appId === "obsidian")).toBeUndefined();
  });

  it("cancels without uninstalling", async () => {
    const user = userEvent.setup();
    const { services } = await openConfirm("obsidian");
    const dialog = await screen.findByRole("dialog", { name: "Uninstall Obsidian?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    const library = await services.install.getLibrary();
    expect(library.installed.find((item) => item.appId === "obsidian")).toBeDefined();
  });

  it("shows an error toast when uninstall fails", async () => {
    const user = userEvent.setup();
    const services = createTestServices();
    vi.spyOn(services.install, "uninstall").mockRejectedValueOnce(
      new ServiceError("internal", "running"),
    );
    await openConfirm("obsidian", services);
    const dialog = await screen.findByRole("dialog", { name: "Uninstall Obsidian?" });
    await user.click(within(dialog).getByRole("button", { name: "Uninstall" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(toast()).toBe("Couldn’t uninstall Obsidian. Try removing it in Windows Settings.");
  });
});
