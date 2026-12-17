import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useDialogStore } from "@/stores/useDialogStore";
import { useSettingsStore } from "@/stores/useSettingsStore";
import { useUiStore } from "@/stores/useUiStore";
import { createTestServices, renderWithProviders } from "@/test/render";
import { DialogHost } from "../DialogHost";
import { ToastHost } from "../ToastHost";

const toast = () => useUiStore.getState().toast?.message;

async function openProxy(services = createTestServices()) {
  const rendered = await renderWithProviders(
    <>
      <DialogHost />
      <ToastHost />
    </>,
    { services },
  );
  act(() => useDialogStore.getState().open({ kind: "proxy" }));
  return rendered;
}

describe("ProxyDialog", () => {
  it("validates and saves a proxy URL, then resets to system default", async () => {
    const user = userEvent.setup();
    await openProxy();
    const dialog = await screen.findByRole("dialog", { name: "Network proxy" });
    const input = within(dialog).getByLabelText("Proxy address");

    await user.type(input, "ftp://invalid");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    expect(await within(dialog).findByRole("alert")).toHaveTextContent(
      "Enter a valid http://, https:// or socks5:// proxy URL.",
    );

    await user.clear(input);
    await user.type(input, "http://127.0.0.1:8080");
    await user.click(within(dialog).getByRole("button", { name: "Save" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(useSettingsStore.getState().settings.proxy).toBe("http://127.0.0.1:8080");
    expect(toast()).toBe("Proxy settings saved");

    act(() => useDialogStore.getState().open({ kind: "proxy" }));
    const reopened = await screen.findByRole("dialog", { name: "Network proxy" });
    await user.click(within(reopened).getByRole("button", { name: "Use system default" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(useSettingsStore.getState().settings.proxy).toBe("");
    expect(toast()).toBe("Using system proxy settings");
  });
});
