import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { vi } from "vitest";
import { useDialogStore } from "@/stores/useDialogStore";
import { useDownloadsStore } from "@/stores/useDownloadsStore";
import { useUiStore } from "@/stores/useUiStore";
import { createTestServices, renderWithProviders } from "@/test/render";
import { DialogHost } from "../DialogHost";
import { ToastHost } from "../ToastHost";

const toast = () => useUiStore.getState().toast?.message;

async function openBundle(services = createTestServices()) {
  const rendered = await renderWithProviders(
    <>
      <DialogHost />
      <ToastHost />
    </>,
    { services },
  );
  act(() => useDialogStore.getState().open({ kind: "bundle" }));
  return rendered;
}

describe("BundleDialog", () => {
  it("copies exported JSON and queues missing apps on import", async () => {
    const user = userEvent.setup();
    const services = createTestServices();
    const copy = vi.spyOn(services.system, "copyToClipboard").mockResolvedValue();
    await openBundle(services);

    const dialog = await screen.findByRole("dialog", { name: "Export & import apps" });
    await user.click(within(dialog).getByRole("button", { name: "Copy JSON" }));
    await waitFor(() => expect(copy).toHaveBeenCalledTimes(1));
    expect(toast()).toBe("App list copied to clipboard");

    await user.click(within(dialog).getByRole("tab", { name: "Import" }));
    const input = within(dialog).getByRole("textbox", { name: "Import" });
    fireEvent.change(input, {
      target: {
        value: JSON.stringify({ format: "paparats-bundle-v1", apps: ["obsidian", "obs"] }),
      },
    });
    expect(within(dialog).getByText("2 apps in bundle · 1 ready to install")).toBeInTheDocument();
    await user.click(within(dialog).getByRole("button", { name: "Install 1 app" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(useDownloadsStore.getState().items.obs).toBeDefined();
    expect(toast()).toBe("Queued 1 app for install");
  });
});
