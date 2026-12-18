import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ShellProvider, useShell } from "@/shell/state";

const URI = "otpauth://totp/GitHub:arthur?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";

vi.mock("@/api", () => ({
  errorMessage: (error: unknown) => String(error),
  onEvent: vi.fn(),
  api: {
    previewTotp: vi.fn(async () => ({ code: "123456", remaining: 20, period: 30 })),
    readTotpQrPicture: vi.fn(async () => URI),
    showTotpQr: vi.fn(async () => ({ size: 21, path: "M0 0h7v1h-7z" })),
    copyTotpSecret: vi.fn(async () => ({ clearsInSeconds: 30 })),
    copyText: vi.fn(async () => ({ clearsInSeconds: 30 })),
  },
}));
vi.mock("@/screens/vault-browser/actions", () => ({
  copied: vi.fn(async () => true),
  copyValue: vi.fn(async () => true),
}));

const { api } = await import("@/api");
const { copyValue } = await import("@/screens/vault-browser/actions");
const { TotpSetupPanel } = await import("./TotpSetup");

/** Shows the overlay the shell was asked for, as the Overlays would. */
function Overlay() {
  const { state } = useShell();
  return state.overlay?.kind === "confirm" ? <div role="alertdialog" data-danger={state.overlay.danger}>{state.overlay.title}</div> : null;
}

function show(props: Partial<Parameters<typeof TotpSetupPanel>[0]> = {}) {
  render(
    <QueryClientProvider client={new QueryClient()}>
      <ShellProvider>
        <TotpSetupPanel title="Set up TOTP" onSave={vi.fn()} onClose={vi.fn()} {...props} />
        <Overlay />
      </ShellProvider>
    </QueryClientProvider>,
  );
  return screen.getByLabelText("Secret key or otpauth:// URI") as HTMLInputElement;
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("setting up TOTP", () => {
  it("masks the secret key until shown, and again when the window is left", () => {
    const secret = show();
    expect(secret.type).toBe("password");

    fireEvent.click(screen.getByRole("button", { name: "Show the secret key" }));
    expect(secret.type).toBe("text");

    act(() => void window.dispatchEvent(new Event("blur")));
    expect(secret.type).toBe("password");
  });

  it("reads a pasted screenshot of the QR code in the backend and fills its URI in", async () => {
    const secret = show();
    const picture = new File([new Uint8Array([0x89, 0x50, 0x4e, 0x47])], "shot.png", { type: "image/png" });

    fireEvent.paste(screen.getByRole("group", { name: "Set up TOTP" }), { clipboardData: { files: [picture] } });

    await waitFor(() => expect(secret.value).toBe(URI));
    expect(api.readTotpQrPicture).toHaveBeenCalledWith("iVBORw==");
  });

  it("copies the code it shows, to finish setting up on the site", async () => {
    const secret = show();
    fireEvent.change(secret, { target: { value: "JBSWY3DPEHPK3PXP" } });

    fireEvent.click(await screen.findByRole("button", { name: "Copy the code 123456" }));

    expect(copyValue).toHaveBeenCalledWith("123456", "TOTP code", true);
  });

  it("asks before removing a saved TOTP, Cancel first", async () => {
    const onRemove = vi.fn(async () => {});
    show({ onRemove, confirmRemove: "The Entry's codes stop." });

    fireEvent.click(screen.getByRole("button", { name: /Remove TOTP/ }));

    const confirm = await screen.findByRole("alertdialog");
    expect(confirm.textContent).toBe("Remove TOTP?");
    expect(confirm.dataset.danger).toBe("true");
    expect(onRemove).not.toHaveBeenCalled();
  });
});

describe("moving a saved TOTP to a phone", () => {
  it("shows its QR code only when asked, and hides it when the window is left", async () => {
    show({ saved: { vault: 1, entry: "e1" } });
    expect(screen.queryByRole("img", { name: "The TOTP's QR code" })).toBeNull();

    await act(async () => fireEvent.click(screen.getByRole("button", { name: /Show QR code/ })));
    expect(api.showTotpQr).toHaveBeenCalledWith(1, "e1");
    expect(screen.getByRole("img", { name: "The TOTP's QR code" })).toBeTruthy();

    act(() => void window.dispatchEvent(new Event("blur")));
    expect(screen.queryByRole("img", { name: "The TOTP's QR code" })).toBeNull();
  });
});
