import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { vi } from "vitest";
import { ServiceError } from "@/services";
import { useDialogStore } from "@/stores/useDialogStore";
import { useDownloadsStore } from "@/stores/useDownloadsStore";
import { useUiStore } from "@/stores/useUiStore";
import { createTestServices, renderWithProviders } from "@/test/render";
import { DialogHost } from "../DialogHost";
import { ToastHost } from "../ToastHost";

const toast = () => useUiStore.getState().toast?.message;

async function openConfirm(appId: string, channelId: string, services = createTestServices()) {
  const rendered = await renderWithProviders(
    <>
      <DialogHost />
      <ToastHost />
    </>,
    { services },
  );
  act(() => useDialogStore.getState().open({ kind: "confirmUnsigned", appId, channelId }));
  return rendered;
}

describe("ConfirmUnsignedDialog", () => {
  it("approves unsigned install for a community channel, clears the error, and retries", async () => {
    const user = userEvent.setup();
    const services = createTestServices();
    const approve = vi.spyOn(services.channels, "approveUnsigned");
    const enqueue = vi.spyOn(services.downloads, "enqueue");
    useDownloadsStore.setState({
      errors: {
        obsidian: {
          code: "unsigned",
          message: "unsigned binary",
          kind: "install",
          version: "1.8.10",
          sizeMb: 78,
        },
      },
    });

    await openConfirm("obsidian", "vitrazh", services);
    const dialog = await screen.findByRole("dialog", { name: "Install unsigned Obsidian?" });
    expect(within(dialog).getByText(/community channel Vitrazh/i)).toBeInTheDocument();

    await user.click(within(dialog).getByRole("button", { name: "Allow and install" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(approve).toHaveBeenCalledWith("obsidian", "vitrazh");
    expect(useDownloadsStore.getState().errors.obsidian).toBeUndefined();
    expect(enqueue).toHaveBeenCalledTimes(1);
  });

  it("cancels without approving or enqueueing", async () => {
    const user = userEvent.setup();
    const services = createTestServices();
    const approve = vi.spyOn(services.channels, "approveUnsigned");
    const enqueue = vi.spyOn(services.downloads, "enqueue");

    await openConfirm("obsidian", "vitrazh", services);
    const dialog = await screen.findByRole("dialog", { name: "Install unsigned Obsidian?" });
    await user.click(within(dialog).getByRole("button", { name: "Cancel" }));
    expect(screen.queryByRole("dialog")).toBeNull();
    expect(approve).not.toHaveBeenCalled();
    expect(enqueue).not.toHaveBeenCalled();
  });

  it("shows an error toast when approval is rejected (e.g. non-community channel)", async () => {
    const user = userEvent.setup();
    const services = createTestServices();
    vi.spyOn(services.channels, "approveUnsigned").mockRejectedValueOnce(
      new ServiceError("invalid", "community only"),
    );

    await openConfirm("obsidian", "paparats", services);
    const dialog = await screen.findByRole("dialog", { name: "Install unsigned Obsidian?" });
    await user.click(within(dialog).getByRole("button", { name: "Allow and install" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(toast()).toBe("Obsidian isn’t signed and wasn’t installed.");
  });
});
