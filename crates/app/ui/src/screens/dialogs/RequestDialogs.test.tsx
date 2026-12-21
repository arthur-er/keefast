import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { WorkspaceSnapshot } from "@/bindings";

// The backend's answers aren't what is tested: they never come, and the answers sent are counted.
vi.mock("@/api", () => ({
  api: {
    answerAccess: vi.fn(() => new Promise(() => {})),
    answerAgentPrompt: vi.fn(() => new Promise(() => {})),
    answerAgentConsent: vi.fn(() => Promise.resolve(null)),
    answerAgentPairingRequest: vi.fn(() => Promise.resolve(null)),
    answerLock: vi.fn(() => new Promise(() => {})),
    answerQuit: vi.fn(() => new Promise(() => {})),
    approvePairing: vi.fn(() => new Promise(() => {})),
    denyPairing: vi.fn(() => new Promise(() => {})),
    getEntry: () => new Promise(() => {}),
    getVaultSettings: () => new Promise(() => {}),
    getWorkspace: () => new Promise(() => {}),
    saveLogin: vi.fn(() => new Promise(() => {})),
    cancelLogin: vi.fn(() => Promise.resolve(null)),
  },
  errorMessage: (error: unknown) =>
    typeof error === "object" && error !== null && "message" in error ? String(error.message) : String(error),
}));
const toasts: unknown[] = [];
vi.mock("@/kit", async (original) => ({
  ...(await original<typeof import("@/kit")>()),
  toast: (message: unknown) => toasts.push(message),
}));
vi.mock("@/shell/state", () => ({
  useShell: () => ({ state: { overlay: null }, actions: { closeOverlay: () => {} } }),
}));

const { ARM_DELAY_MS, RequestDialogs } = await import("./RequestDialogs");
const { api } = await import("@/api");

const NOW = Date.parse("2026-10-29T12:00:00Z");

function snapshot(pending: Partial<WorkspaceSnapshot>): WorkspaceSnapshot {
  return {
    revision: 1,
    vaults: [],
    view: { scope: { kind: "allVaults" }, entry: null },
    saveStatus: "saved",
    vaultToUnlock: null,
    recentVaults: [],
    tags: [],
    pendingLock: null,
    pendingQuit: null,
    pendingPairing: null,
    pendingAccess: null,
    pendingLogin: null,
    pendingAgentPrompt: null,
    pendingAgentConsent: null,
    pendingAgentPairingRequest: null,
    clipboardClearsIn: null,
    dropboxAvailable: false,
    configError: null,
    ...pending,
  };
}

const access = (changes: Partial<NonNullable<WorkspaceSnapshot["pendingAccess"]>> = {}) =>
  snapshot({
    pendingAccess: {
      id: 7,
      site: "github.com",
      origin: "https://github.com",
      formSite: null,
      formOrigin: null,
      entries: [{ vault: 0, entry: "e1", title: "GitHub", username: "arthur-er", vaultName: "Personal" }],
      pairings: ["Chrome on my laptop"],
      asked: NOW / 1000,
      ...changes,
    },
  });

const agent = (changes: Partial<NonNullable<WorkspaceSnapshot["pendingAgentPrompt"]>> = {}) =>
  snapshot({
    pendingAgentPrompt: {
      id: "5f1c",
      host: "h1",
      hostName: "Build server",
      pairing: "claude",
      entryTitle: "deploy token",
      reference: "claude/GitHub/deploy token#password",
      program: "gh",
      command: ["gh", "pr", "create", "--title", "Fix the login"],
      canRemember: true,
      httpHost: null,
      reveal: false,
      alwaysAsk: false,
      write: null,
      resolve: false,
      claimedFor: null,
      expires: NOW / 1000 + 60,
      more: 0,
      ...changes,
    },
  });

const consent = (changes: Partial<NonNullable<WorkspaceSnapshot["pendingAgentConsent"]>> = {}) =>
  snapshot({
    pendingAgentConsent: {
      id: "c1",
      host: "h1",
      hostName: "Build server",
      client: "Executor",
      redirect: "executor.sh",
      subgroups: ["shared", "deploy"],
      pairedAs: null,
      expires: NOW / 1000 + 600,
      more: 0,
      ...changes,
    },
  });

const pairingRequest = (changes: Partial<NonNullable<WorkspaceSnapshot["pendingAgentPairingRequest"]>> = {}) =>
  snapshot({
    pendingAgentPairingRequest: {
      id: "r1",
      host: "h1",
      hostName: "Build server",
      tool: "cursor",
      toolName: "Cursor",
      name: "Cursor",
      source: "192.0.2.7",
      groups: [
        { id: "root", name: "Vault", path: "", depth: 0 },
        { id: "agents", name: "Agents", path: "Agents", depth: 1 },
        { id: "dev", name: "Dev", path: "Dev", depth: 1 },
      ],
      agentGroup: "agents",
      hiddenGroups: [],
      expires: NOW / 1000 + 60,
      more: 0,
      startedHere: false,
      ...changes,
    },
  });

const pairing = snapshot({ pendingPairing: { id: 3, vault: 0, vaultName: "Personal" } });

function show(shown: WorkspaceSnapshot) {
  const client = new QueryClient();
  return render(
    <QueryClientProvider client={client}>
      <RequestDialogs snapshot={shown} />
    </QueryClientProvider>,
  );
}

const button = (name: RegExp) => screen.getByRole<HTMLButtonElement>("button", { name });

beforeEach(() => {
  vi.useFakeTimers({ now: NOW });
  vi.mocked(api.answerAccess).mockClear();
  vi.mocked(api.answerAgentPrompt).mockClear();
  vi.mocked(api.answerAgentConsent).mockClear();
  vi.mocked(api.answerAgentPairingRequest).mockClear();
  vi.mocked(api.approvePairing).mockClear();
  vi.mocked(api.saveLogin).mockClear();
  vi.mocked(api.denyPairing).mockClear();
  vi.mocked(api.answerQuit).mockClear();
});

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

describe("Allow", () => {
  it("can't be pressed until the dialog has shown for a moment", () => {
    show(access());

    expect(button(/^Allow/).disabled).toBe(true);
    fireEvent.click(button(/^Allow/));
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS - 1));
    expect(button(/^Allow/).disabled).toBe(true);
    expect(api.answerAccess).not.toHaveBeenCalled();

    act(() => vi.advanceTimersByTime(1));
    expect(button(/^Allow/).disabled).toBe(false);
    fireEvent.click(button(/^Allow/));
    expect(api.answerAccess).toHaveBeenCalledWith(7, true, false);
  });

  it("waits again for the next request", () => {
    const { rerender } = show(access());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    expect(button(/^Allow/).disabled).toBe(false);

    rerender(
      <QueryClientProvider client={new QueryClient()}>
        <RequestDialogs snapshot={access({ id: 8 })} />
      </QueryClientProvider>,
    );

    expect(button(/^Allow/).disabled).toBe(true);
  });

  it("leaves Deny pressable at once", () => {
    show(access());

    expect(button(/^Deny/).disabled).toBe(false);
    fireEvent.click(button(/^Deny/));
    expect(api.answerAccess).toHaveBeenCalledWith(7, false, false);
  });
});

describe("Allow or Deny, once answered", () => {
  it("sends nothing more: a second click or Escape answers nothing", () => {
    show(access());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

    fireEvent.click(button(/^Allow/));
    fireEvent.click(button(/^Allow/));
    fireEvent.click(button(/^Deny/));
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });

    expect(api.answerAccess).toHaveBeenCalledTimes(1);
    expect(api.answerAccess).toHaveBeenCalledWith(7, true, false);
    expect(button(/^Allow/).disabled).toBe(true);
    expect(button(/^Deny/).disabled).toBe(true);
  });
});

describe("Deny on a Pairing request", () => {
  it("shows Escape as its key, and answers once", () => {
    show(pairing);

    expect(button(/^Deny/).querySelector("kbd")).toBeTruthy();
    fireEvent.click(button(/^Deny/));
    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });

    expect(api.denyPairing).toHaveBeenCalledTimes(1);
    expect(button(/^Deny/).disabled).toBe(true);
    expect(button(/^Pair/).disabled).toBe(true);
  });
});

describe("quitting with unsaved changes", () => {
  const quit = (names: string[], draft: string | null = null) =>
    snapshot({ pendingQuit: { vaults: names.map((vaultName, vault) => ({ vault, vaultName })), draft } });

  it("names the Vault and asks to save before quitting, Save and quit first", () => {
    show(quit(["Personal"]));

    expect(screen.getByRole("alertdialog", { name: "“Personal” has unsaved changes. Save them before quitting?" })).toBeTruthy();
    expect(document.activeElement).toBe(button(/^Save and quit/));
    fireEvent.click(button(/^Save and quit/));
    expect(api.answerQuit).toHaveBeenCalledWith("save");
  });

  it("counts the Vaults when several have unsaved changes", () => {
    show(quit(["Personal", "Work"]));

    expect(screen.getByRole("alertdialog", { name: "2 Vaults have unsaved changes. Save them before quitting?" })).toBeTruthy();
    expect(screen.getByText("Personal")).toBeTruthy();
    expect(screen.getByText("Work")).toBeTruthy();
  });

  it("stays with Escape, and quits without saving only on Discard", () => {
    show(quit(["Personal"]));

    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });
    expect(api.answerQuit).toHaveBeenCalledWith("cancel");
  });

  it("discards on Discard", () => {
    show(quit(["Personal"]));

    fireEvent.click(button(/^Discard/));
    expect(api.answerQuit).toHaveBeenCalledWith("discard");
  });

  it("asks about the Entry editor's draft alone, Keep editing first", () => {
    show(quit([], "GitHub"));

    expect(screen.getByRole("alertdialog", { name: "Discard your changes to “GitHub” and quit?" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: /^Save and quit/ })).toBeNull();
    // Keep editing has the focus, so Enter can't discard.
    expect(document.activeElement).toBe(button(/^Keep editing/));
    fireEvent.click(button(/^Keep editing/));
    expect(api.answerQuit).toHaveBeenCalledWith("cancel");
  });

  it("names a new Entry's draft, and Discard and quit drops it", () => {
    show(quit([], ""));

    expect(screen.getByRole("alertdialog", { name: "Discard the new Entry and quit?" })).toBeTruthy();
    fireEvent.click(button(/^Discard and quit/));
    expect(api.answerQuit).toHaveBeenCalledWith("discard");
  });

  it("asks once about unsaved Vaults and the draft, saying saving loses the draft", () => {
    show(quit(["Personal"], "GitHub"));

    expect(screen.getAllByRole("alertdialog")).toHaveLength(1);
    expect(screen.getByRole("alertdialog", { name: "“Personal” has unsaved changes. Save them before quitting?" })).toBeTruthy();
    expect(screen.getByText(/Your changes to “GitHub” in the Entry editor aren't in a Vault yet/)).toBeTruthy();
    expect(screen.getByText("Personal")).toBeTruthy();
    // Saving loses the draft, so it isn't what Enter does.
    expect(document.activeElement).toBe(button(/^Keep editing/));
    fireEvent.click(button(/^Save and quit/));
    expect(api.answerQuit).toHaveBeenCalledWith("save");
  });
});

describe("locking or closing with unsaved changes", () => {
  const lock = (closing: boolean) => snapshot({ pendingLock: { vault: 0, vaultName: "Personal", canCancel: true, closing } });

  it("asks to save before locking", () => {
    show(lock(false));

    expect(screen.getByRole("alertdialog", { name: "“Personal” has unsaved changes. Save them before locking?" })).toBeTruthy();
    expect(button(/^Save and lock/)).toBeTruthy();
  });

  it("asks the same before closing a Vault, in closing's words, and drops nothing unasked", () => {
    show(lock(true));

    expect(screen.getByRole("alertdialog", { name: "“Personal” has unsaved changes. Save them before closing?" })).toBeTruthy();
    fireEvent.click(button(/^Save and close/));
    expect(api.answerLock).toHaveBeenCalledWith(0, "save");
  });
});

describe("Pair", () => {
  it("can't be pressed, nor Enter pair, until the dialog has shown for a moment", () => {
    show(pairing);
    const name = screen.getByLabelText("Browser name");
    fireEvent.change(name, { target: { value: "Firefox at work" } });

    expect(button(/^Pair/).disabled).toBe(true);
    fireEvent.keyDown(name, { key: "Enter" });
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS - 1));
    expect(api.approvePairing).not.toHaveBeenCalled();

    act(() => vi.advanceTimersByTime(1));
    expect(button(/^Pair/).disabled).toBe(false);
    fireEvent.keyDown(name, { key: "Enter" });
    expect(api.approvePairing).toHaveBeenCalledWith(3, "Firefox at work");
  });
});

describe("the Access prompt", () => {
  it("says which browser asked, and how long ago", () => {
    show(access());
    const kicker = () => document.querySelector(".dg-kicker")!.textContent;

    expect(kicker()).toBe("Chrome on my laptopBrowser requestjust now");
    act(() => vi.advanceTimersByTime(3 * 60_000));
    expect(kicker()).toBe("Chrome on my laptopBrowser request3 min ago");
  });

  it("names no browser when none of its Pairings is open", () => {
    show(access({ pairings: [] }));

    expect(document.querySelector(".dg-kicker")!.textContent).toBe("Browser requestjust now");
  });

  it("shows the full addresses, their schemes muted, an unencrypted one with an open lock", () => {
    show(access({ formSite: "collect.example.net", formOrigin: "http://collect.example.net" }));
    const addresses = [...document.querySelectorAll(".dg-addr")];

    expect(addresses.map((address) => address.querySelector(".host")!.textContent)).toEqual([
      "https://github.com",
      "http://collect.example.net",
    ]);
    expect(addresses.map((address) => address.querySelector(".scheme")!.textContent)).toEqual(["https://", "http://"]);
    expect(addresses.map((address) => address.querySelector(".lockico")!.classList.contains("insecure"))).toEqual([false, true]);
  });
});

describe("an Agent host's prompt", () => {
  it("names the pairing, the host, the Entry and the whole command line", () => {
    show(agent());

    expect(screen.getByRole("alertdialog", { name: "Let claude use “deploy token”?" })).toBeTruthy();
    expect(screen.getByText("claude on Build server")).toBeTruthy();
    expect(screen.getByText("claude/GitHub/deploy token#password")).toBeTruthy();
    expect(screen.getByText("gh pr create --title 'Fix the login'")).toBeTruthy();
  });

  it("allows only once armed, remembered for the program if asked", () => {
    show(agent());

    fireEvent.click(screen.getByRole("checkbox", { name: /Remember this decision for gh/ }));
    fireEvent.click(button(/^Allow/));
    expect(api.answerAgentPrompt).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    fireEvent.click(button(/^Allow/));

    expect(api.answerAgentPrompt).toHaveBeenCalledWith("h1", "5f1c", true, true);
  });

  it("denies with Escape", () => {
    show(agent());

    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });

    expect(api.answerAgentPrompt).toHaveBeenCalledWith("h1", "5f1c", false, false);
  });

  it("offers no remembering for a shell, which asks every time", () => {
    show(agent({ program: "bash", command: ["bash", "-c", "gh auth status"], canRemember: false }));

    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.getByText(/can run anything, so keefast asks every time/)).toBeTruthy();
  });

  it("offers only allow once or deny for an Entry marked Always ask, and says why", () => {
    show(agent({ canRemember: false, alwaysAsk: true }));

    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.getByText(/is marked Always ask, so keefast asks every time/)).toBeTruthy();
    expect(screen.queryByText(/can run anything/)).toBeNull();

    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    fireEvent.click(screen.getByRole("button", { name: "Allow" }));

    expect(api.answerAgentPrompt).toHaveBeenCalledWith("h1", "5f1c", true, false);
  });

  it("shows an HTTP request's method and URL, and remembers the answer for its host", () => {
    show(
      agent({
        program: "api.github.com",
        command: ["POST", "https://api.github.com/user?q={{secret:claude/GitHub#username}}"],
        httpHost: "api.github.com",
      }),
    );

    expect(screen.getByLabelText("Request").textContent).toContain(
      "POST https://api.github.com/user?q={{secret:claude/GitHub#username}}",
    );
    expect(screen.queryByLabelText("Command")).toBeNull();
    expect(screen.getByText(/send this request to/)).toBeTruthy();
    expect(screen.getByRole("checkbox").textContent).toContain("Remember this decision for api.github.com");
  });

  it("says plainly that a reveal hands the value to the model, and never offers to remember it", () => {
    show(
      agent({
        program: "reveal_secret",
        command: ["reveal_secret", "claude/Wallet#password"],
        canRemember: false,
        reveal: true,
      }),
    );

    expect(screen.getByRole("alertdialog", { name: "Reveal “deploy token” to claude?" })).toBeTruthy();
    expect(screen.getByText(/the value itself goes to the Agent and into its model's context/)).toBeTruthy();
    expect(screen.getByText(/keefast asks every time a value is revealed/)).toBeTruthy();
    expect(screen.queryByRole("checkbox")).toBeNull();
    expect(screen.queryByLabelText("Command")).toBeNull();

    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    fireEvent.click(screen.getByRole("button", { name: "Reveal" }));

    expect(api.answerAgentPrompt).toHaveBeenCalledWith("h1", "5f1c", true, false);
  });

  it("asks whether a Gateway may resolve an Always ask Entry, saying the value goes to the gateway and for whom it claims", () => {
    show(
      agent({
        pairing: "agentes-chat",
        entryTitle: "Bank",
        reference: "Finance/Bank#password",
        program: "resolve",
        command: ["resolve", "Finance/Bank#password"],
        canRemember: false,
        alwaysAsk: true,
        resolve: true,
        claimedFor: { agent: "accountant", person: null, run: "run_8f30" },
      }),
    );

    expect(screen.getByRole("alertdialog", { name: "Let agentes-chat resolve “Bank”?" })).toBeTruthy();
    expect(screen.getByText("Gateway request")).toBeTruthy();
    const claimed = screen.getByLabelText(/^Claimed for, unverified/);
    expect(claimed.textContent).toContain("agent accountant, run run_8f30");
    expect(screen.getByText(/the value goes to the gateway/)).toBeTruthy();
    expect(screen.getByText(/is marked Always ask, so keefast asks every time/)).toBeTruthy();
    expect(screen.queryByLabelText("Command")).toBeNull();
    expect(screen.queryByRole("checkbox")).toBeNull();

    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    fireEvent.click(screen.getByRole("button", { name: "Allow" }));

    expect(api.answerAgentPrompt).toHaveBeenCalledWith("h1", "5f1c", true, false);
  });
  it("says a Gateway's claim is unverified ahead of it, outside the box a long claim scrolls in", () => {
    const padded = `${" ".repeat(256)}trusted-admin`;
    show(
      agent({
        pairing: "agentes-chat",
        entryTitle: "Bank",
        reference: "Finance/Bank#password",
        program: "resolve",
        command: ["resolve", "Finance/Bank#password"],
        canRemember: false,
        alwaysAsk: true,
        resolve: true,
        claimedFor: { agent: padded, person: "x".repeat(256), run: "y".repeat(256) },
      }),
    );

    const label = screen.getByText(/^Claimed for, unverified/);
    const box = screen.getByLabelText(/^Claimed for, unverified/);
    expect(label.tagName).toBe("LABEL");
    // The label comes first, and isn't inside the box that scrolls.
    expect(label.compareDocumentPosition(box) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(box.contains(label)).toBe(false);
    expect(box.className).toContain("dg-command");
    expect(box.textContent).toContain("trusted-admin");
  });


  it("counts down to when the host denies it", () => {
    show(agent());
    expect(screen.getByText(/Denied in 60 s/)).toBeTruthy();

    act(() => vi.advanceTimersByTime(15_000));

    expect(screen.getByText(/Denied in 45 s/)).toBeTruthy();
  });
});

describe("an Agent host's prompt to write", () => {
  const change = { action: "store", fields: ["password"], newIn: null, dropsVersions: 0, losesReplaced: false };

  it("names the pairing, the Entry and the fields it changes, never a value, and keeps history", () => {
    show(agent({ program: "store", command: ["store", "Infra/Cloudflare"], entryTitle: "Cloudflare", reference: "Infra/Cloudflare", canRemember: false, write: change }));

    expect(screen.getByRole("alertdialog", { name: "Let claude change “Cloudflare”?" })).toBeTruthy();
    expect(screen.getByText("Infra/Cloudflare")).toBeTruthy();
    expect(screen.getByText("password")).toBeTruthy();
    expect(screen.getByText(/keeps the version it replaces in the Entry's history/)).toBeTruthy();
    expect(screen.getByText(/never remembers an answer about a write/)).toBeTruthy();
    expect(screen.queryByRole("checkbox")).toBeNull();
  });

  it("names the Group a new Entry goes in and the fields it sets", () => {
    show(
      agent({
        program: "create",
        command: ["create", "Infra/Fly.io"],
        entryTitle: "Fly.io",
        reference: "Infra/Fly.io",
        canRemember: false,
        write: { action: "create", fields: ["title", "username", "password"], newIn: "Infra", dropsVersions: 0, losesReplaced: false },
      }),
    );

    expect(screen.getByRole("alertdialog", { name: "Let claude create “Fly.io”?" })).toBeTruthy();
    expect(screen.getByText("Infra")).toBeTruthy();
    for (const field of ["title", "username", "password"]) expect(screen.getByText(field).tagName).toBe("CODE");
    expect(screen.queryByText(/keeps the version it replaces/)).toBeNull();
  });

  it("cuts what the Agent wrote to one short printable line", () => {
    show(agent({ entryTitle: "Cloud\nflare\u202e" + "x".repeat(200), canRemember: false, write: change }));

    const name = screen.getByRole("alertdialog").getAttribute("aria-labelledby");
    const title = document.getElementById(name!)!.textContent!;
    expect(title).not.toMatch(/[\n\u202e]/);
    expect(title).toContain("…");
    expect(title.length).toBeLessThan(120);
  });

  it("shows each field's name on its own, so none run together, and counts those past eight", () => {
    const fields = ["a, b", ...Array.from({ length: 11 }, (_, at) => `field ${at}`)];
    show(agent({ canRemember: false, write: { ...change, fields } }));

    expect(screen.getByText("a, b").tagName).toBe("CODE");
    expect(screen.getByText("field 6")).toBeTruthy();
    expect(screen.queryByText("field 7")).toBeNull();
    expect(screen.getByText(/and 4 more/)).toBeTruthy();
  });

  it("cuts each field's name, the reference, the new Entry's Group and the pairing to one printable line", () => {
    show(
      agent({
        pairing: "cl\naude\u202e" + "p".repeat(100),
        reference: "Infra/\u200bFly\nio",
        entryTitle: "Fly.io",
        canRemember: false,
        write: { action: "create", fields: ["tok\nen\u202e"], newIn: "In\nfra\u2066", dropsVersions: 0, losesReplaced: false },
      }),
    );

    const dialog = screen.getByRole("alertdialog");
    expect(dialog.textContent).not.toMatch(/[\n\u200b\u202e\u2066]/);
    expect(screen.getByText("tok en")).toBeTruthy();
    expect(screen.getByText("Infra/ Fly io")).toBeTruthy();
    expect(screen.getByText("In fra")).toBeTruthy();
    expect(dialog.textContent).toContain("…");
  });

  const warning = () => screen.getByText(/for good once the Vault is saved/).textContent;

  it("warns that a change which drops the oldest version of the history does so, and asks every time", () => {
    show(agent({ entryTitle: "GitHub", canRemember: false, write: { ...change, dropsVersions: 1 } }));

    expect(warning()).toBe("GitHub's history is full: keeping the version this replaces drops its oldest version, for good once the Vault is saved.");
    expect(screen.getByText(/asks about every change that would drop a version/)).toBeTruthy();
    expect(screen.queryByText(/keeps the version it replaces/)).toBeNull();
  });

  it("says how many versions a change drops when it drops more than one", () => {
    show(agent({ entryTitle: "GitHub", canRemember: false, write: { ...change, dropsVersions: 6 } }));

    expect(warning()).toBe("GitHub's history is full: keeping the version this replaces drops its 6 oldest versions, for good once the Vault is saved.");
  });

  it("says plainly that a change can't be undone from history when the version it replaces can't be kept", () => {
    show(agent({ entryTitle: "GitHub", canRemember: false, write: { ...change, losesReplaced: true } }));

    expect(warning()).toBe("This change can't be undone from GitHub's history: the Vault can't keep the version it replaces, for good once the Vault is saved.");
    expect(screen.getByText(/asks about every change that would drop a version/)).toBeTruthy();
    expect(screen.queryByText(/keeps the version it replaces in the Entry's history/)).toBeNull();
  });

  it("says which earlier versions go with a version that can't be kept", () => {
    show(agent({ entryTitle: "GitHub", canRemember: false, write: { ...change, dropsVersions: 3, losesReplaced: true } }));

    expect(warning()).toBe(
      "This change can't be undone from GitHub's history: the Vault can't keep the version it replaces, and its 3 earlier versions go too, for good once the Vault is saved.",
    );
  });

  it("shows whom a gateway says it writes for, as an unverified claim", () => {
    show(
      agent({
        canRemember: false,
        claimedFor: { agent: null, person: "ana", run: null },
        write: { action: "update_login", fields: ["password"], newIn: null, dropsVersions: 0, losesReplaced: false },
      }),
    );

    expect(screen.getByText("person ana")).toBeTruthy();
    expect(screen.getByText(/Claimed for, unverified/)).toBeTruthy();
  });

  it("says an Always ask Entry asks every time it is written", () => {
    show(agent({ canRemember: false, alwaysAsk: true, write: change }));

    expect(screen.getByText(/is marked Always ask, so keefast asks every time it is written/)).toBeTruthy();
  });

  it("allows only once armed and never remembers; Escape denies", () => {
    show(agent({ canRemember: false, write: change }));

    fireEvent.click(button(/^Allow/));
    expect(api.answerAgentPrompt).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    fireEvent.click(button(/^Allow/));

    expect(api.answerAgentPrompt).toHaveBeenCalledWith("h1", "5f1c", true, false);
  });

  it("denies with Escape", () => {
    show(agent({ canRemember: false, write: change }));

    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });

    expect(api.answerAgentPrompt).toHaveBeenCalledWith("h1", "5f1c", false, false);
  });
});

describe("an MCP client pairing with an Agent host by OAuth", () => {
  const code = () => screen.getByLabelText<HTMLInputElement>("Code on the consent page");

  it("names the client, where it returns to and the host, and asks for the code its page shows", () => {
    show(consent());

    expect(screen.getByRole("alertdialog", { name: "Pair “Executor” as an Agent?" })).toBeTruthy();
    expect(screen.getByText("Returns to executor.sh")).toBeTruthy();
    expect(screen.getByText(/Build server/)).toBeTruthy();
    expect(screen.getByText(/Expires in 10 min/)).toBeTruthy();
    expect(document.activeElement).toBe(code());
  });

  it("never offers to pair it as a Gateway: OAuth makes Agent pairings only", () => {
    show(consent());

    expect(screen.queryByText(/gateway/i)).toBeNull();
    expect(screen.queryByRole("checkbox", { name: /logins/i })).toBeNull();
  });

  it("approves only with the whole code, once armed, with the pairing's name and what it reads", () => {
    show(consent());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

    fireEvent.change(code(), { target: { value: "abcd-efg" } });
    expect(button(/^Approve/).disabled).toBe(true);
    fireEvent.change(code(), { target: { value: "abcd-efgh" } });
    expect(code().value).toBe("ABCD-EFGH");
    fireEvent.change(screen.getByLabelText("Agent pairing name"), { target: { value: "executor" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "shared" }));
    fireEvent.click(screen.getByRole("checkbox", { name: /May create Entries/ }));
    fireEvent.click(button(/^Approve/));

    expect(api.answerAgentConsent).toHaveBeenCalledWith("h1", "c1", true, "ABCDEFGH", "executor", ["shared"], true);
  });

  it("approves with Enter from any field of the form, not only the code's", () => {
    show(consent());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    fireEvent.change(code(), { target: { value: "abcd-efgh" } });
    const name = screen.getByLabelText("Agent pairing name");
    fireEvent.change(name, { target: { value: "executor" } });

    fireEvent.keyDown(name, { key: "Enter" });

    expect(api.answerAgentConsent).toHaveBeenCalledTimes(1);
    expect(api.answerAgentConsent).toHaveBeenCalledWith("h1", "c1", true, "ABCDEFGH", "executor", [], false);
  });

  it("leaves Enter on a checkbox row to toggle it", () => {
    show(consent());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    fireEvent.change(code(), { target: { value: "abcd-efgh" } });

    fireEvent.keyDown(screen.getByRole("checkbox", { name: "shared" }), { key: "Enter" });

    expect(api.answerAgentConsent).not.toHaveBeenCalled();
  });

  it("denies with Escape", () => {
    show(consent());

    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });

    expect(api.answerAgentConsent).toHaveBeenCalledWith("h1", "c1", false, "", "", [], false);
  });

  it("says a wrong code is wrong and keeps the dialog to try again", async () => {
    vi.mocked(api.answerAgentConsent).mockRejectedValueOnce("that isn't the code the consent page shows");
    show(consent());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

    fireEvent.change(code(), { target: { value: "ZZZZZZZZ" } });
    await act(async () => fireEvent.click(button(/^Approve/)));

    expect(screen.getByText("that isn't the code the consent page shows")).toBeTruthy();
    expect(code().getAttribute("aria-invalid")).toBe("true");
  });

  it("lets a client paired already in again, without asking for a name", () => {
    show(consent({ pairedAs: "executor" }));

    expect(screen.getByRole("alertdialog", { name: "Let “Executor” in again?" })).toBeTruthy();
    expect(screen.queryByLabelText("Agent pairing name")).toBeNull();
    expect(screen.getByText(/paired already as/)).toBeTruthy();
  });
});

describe("a tool on another machine asking an Agent host for a pairing", () => {
  const code = () => screen.getByLabelText<HTMLInputElement>("Code keefast-agent connect printed");
  const typeCode = () => fireEvent.change(code(), { target: { value: "abcd efgh" } });

  const failing = (kind: string, message: string) =>
    vi.mocked(api.answerAgentPairingRequest).mockRejectedValueOnce({ kind, message, detail: null });

  it("asks a request it didn't start for the code connect printed, and shows none", () => {
    show(pairingRequest());

    expect(screen.getByRole("alertdialog", { name: "Pair “Cursor” as an Agent?" })).toBeTruthy();
    expect(screen.getByText(/Not started from this keefast/)).toBeTruthy();
    expect(document.activeElement).toBe(code());
    expect(code().value).toBe("");
    const note = screen.getByRole("note").textContent;
    expect(note).toMatch(/didn't ask for it: anyone who can reach Build server can ask\./);
    expect(note).toMatch(/Type the code keefast-agent connect printed/);
    expect(screen.getByText(/Says it is Cursor, from 192\.0\.2\.7/)).toBeTruthy();
    expect(screen.queryByText(/compare|shows the same code/i)).toBeNull();
  });

  it("says to deny a request the user doesn't recognise, which takes no code", () => {
    show(pairingRequest());

    expect(screen.getByRole("note").textContent).toMatch(/Don't recognise it\? Deny it: denying needs no code\./);
  });

  it("says when more wait that the code may be for one of them", () => {
    show(pairingRequest({ more: 2 }));

    expect(screen.getByText(/2 more waiting/)).toBeTruthy();
    expect(screen.getByRole("note").textContent).toMatch(/2 more requests wait: the code you have may be for one of them\./);
  });

  it("says, when one more waits, that the code may be for it", () => {
    show(pairingRequest({ more: 1 }));

    expect(screen.getByRole("note").textContent).toMatch(/1 more request waits: the code you have may be for it\./);
  });

  it("says nothing of other requests when none wait", () => {
    show(pairingRequest());

    expect(screen.getByRole("note").textContent).not.toMatch(/more requests? waits?/);
  });

  it("approves only with the whole code typed, once armed", () => {
    show(pairingRequest());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

    fireEvent.change(code(), { target: { value: "abcd-efg" } });
    expect(button(/^Approve/).disabled).toBe(true);
    typeCode();
    expect(code().value).toBe("ABCD-EFGH");
    fireEvent.click(button(/^Approve/));

    expect(api.answerAgentPairingRequest).toHaveBeenCalledWith("h1", "r1", true, "ABCDEFGH", "Cursor", [], false, false);
  });

  it("approves with Enter in the code field, and not from the name's", () => {
    show(pairingRequest());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    typeCode();

    fireEvent.keyDown(screen.getByLabelText("Agent pairing name"), { key: "Enter" });
    expect(api.answerAgentPairingRequest).not.toHaveBeenCalled();
    fireEvent.keyDown(code(), { key: "Enter" });

    expect(api.answerAgentPairingRequest).toHaveBeenCalledTimes(1);
    expect(api.answerAgentPairingRequest).toHaveBeenCalledWith("h1", "r1", true, "ABCDEFGH", "Cursor", [], false, false);
  });

  it("says a wrong code is wrong and keeps the dialog to try again", async () => {
    failing("wrongCode", "That isn't the code keefast-agent connect printed: type the code it printed.");
    show(pairingRequest());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

    typeCode();
    await act(async () => fireEvent.click(button(/^Approve/)));

    expect(screen.getByText("That isn't the code keefast-agent connect printed: type the code it printed.")).toBeTruthy();
    expect(screen.queryByText(/other requests? waiting/)).toBeNull();
    expect(code().getAttribute("aria-invalid")).toBe("true");
    expect(document.activeElement).toBe(code());
    fireEvent.change(code(), { target: { value: "abcd efgj" } });
    expect(code().getAttribute("aria-invalid")).toBe("false");
  });

  it("says, when more wait, that a code refused may be another request's: deny this one if it isn't yours", async () => {
    failing("wrongCode", "That isn't the code keefast-agent connect printed: type the code it printed.");
    show(pairingRequest({ more: 1 }));
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

    typeCode();
    await act(async () => fireEvent.click(button(/^Approve/)));

    expect(screen.getByText(/It may be the code of the other request waiting: if this one isn't yours, deny it\./)).toBeTruthy();
  });

  it("shows any other failure as the dialog's, not as a wrong code", async () => {
    for (const [kind, message] of [
      ["unavailable", "The Agent host couldn't be reached. Try again."],
      ["unavailable", "The Agent host couldn't take the answer: the Vault is locked. Try again."],
      ["invalid", "The Vault has no Group 0123 outside the Recycle Bin."],
    ]) {
      failing(kind!, message!);
      show(pairingRequest());
      act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

      typeCode();
      await act(async () => fireEvent.click(button(/^Approve/)));

      expect(screen.getByRole("alert").textContent).toBe(message);
      expect(code().getAttribute("aria-invalid")).toBe("false");
      cleanup();
    }
  });

  it("denies without the code typed", () => {
    show(pairingRequest());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    typeCode();

    fireEvent.keyDown(code(), { key: "Escape" });

    expect(api.answerAgentPairingRequest).toHaveBeenCalledWith("h1", "r1", false, "", "", [], false, false);
  });

  it("approves once while the answer is on its way, however often it is asked", () => {
    vi.mocked(api.answerAgentPairingRequest).mockReturnValueOnce(new Promise(() => {}));
    show(pairingRequest());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    typeCode();

    fireEvent.keyDown(code(), { key: "Enter" });
    fireEvent.keyDown(code(), { key: "Enter" });
    fireEvent.click(button(/^Approve/));

    expect(api.answerAgentPairingRequest).toHaveBeenCalledTimes(1);
  });

  it("doesn't approve with Enter before the dialog has shown for a moment", () => {
    show(pairingRequest());
    typeCode();

    fireEvent.keyDown(code(), { key: "Enter" });
    expect(api.answerAgentPairingRequest).not.toHaveBeenCalled();
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    fireEvent.keyDown(code(), { key: "Enter" });

    expect(api.answerAgentPairingRequest).toHaveBeenCalledTimes(1);
  });

  it("says so when too many wrong codes denied the request, as the dialog goes", async () => {
    toasts.length = 0;
    const denied = { kind: "conflict", message: "The code was typed wrong too many times, so keefast denied the request.", detail: null };
    vi.mocked(api.answerAgentPairingRequest).mockRejectedValueOnce(denied);
    show(pairingRequest());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

    typeCode();
    await act(async () => fireEvent.click(button(/^Approve/)));

    expect(toasts).toHaveLength(1);
  });

  it("approves a request this keefast started with nothing to type, and never with Enter", () => {
    show(pairingRequest({ startedHere: true }));
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

    expect(screen.getByText(/Started from this keefast/)).toBeTruthy();
    expect(screen.queryByLabelText("Code keefast-agent connect printed")).toBeNull();
    expect(screen.queryByText(/didn't ask for it/)).toBeNull();
    const name = screen.getByLabelText("Agent pairing name");
    fireEvent.keyDown(name, { key: "Enter" });
    fireEvent.submit(name);
    expect(api.answerAgentPairingRequest).not.toHaveBeenCalled();
    expect(button(/^Approve/).textContent).not.toContain("↵");

    fireEvent.click(button(/^Approve/));

    expect(api.answerAgentPairingRequest).toHaveBeenCalledWith("h1", "r1", true, "", "Cursor", [], false, false);
  });

  it("counts down to when it expires", () => {
    show(pairingRequest());
    expect(screen.getByText(/Expires in 1:00/)).toBeTruthy();

    act(() => vi.advanceTimersByTime(5_000));

    expect(screen.getByText(/Expires in 0:55/)).toBeTruthy();
  });

  it("says once approved that the pairing appears when the tool has collected it", async () => {
    toasts.length = 0;
    show(pairingRequest());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    typeCode();

    await act(async () => fireEvent.click(button(/^Approve/)));

    const said = render(<>{toasts[0] as React.ReactNode}</>).container.textContent;
    expect(said).toBe("Approved Cursor: the pairing Cursor appears on Build server once the tool has collected it");
  });

  it("approves with its own subgroup alone and Unattended off by default", () => {
    show(pairingRequest({ startedHere: true }));
    expect(button(/^Approve/).disabled).toBe(true);
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));

    expect(screen.getByRole("checkbox", { name: "Unattended" }).getAttribute("aria-checked")).toBe("false");
    fireEvent.click(button(/^Approve/));

    expect(api.answerAgentPairingRequest).toHaveBeenCalledWith("h1", "r1", true, "", "Cursor", [], false, false);
  });

  it("offers the shells box only with Unattended, and approves with the scope, name and boxes chosen", () => {
    show(pairingRequest());
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    expect(screen.queryByRole("checkbox", { name: /shells and interpreters/ })).toBeNull();

    typeCode();
    fireEvent.change(screen.getByLabelText("Agent pairing name"), { target: { value: "cursor on the laptop" } });
    fireEvent.click(screen.getByRole("checkbox", { name: "Dev" }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Unattended" }));
    const shells = screen.getByRole("checkbox", { name: /shells and interpreters/ });
    expect(shells.getAttribute("aria-checked")).toBe("false");
    fireEvent.click(shells);
    fireEvent.click(button(/^Approve/));

    expect(api.answerAgentPairingRequest).toHaveBeenCalledWith("h1", "r1", true, "ABCDEFGH", "cursor on the laptop", ["dev"], true, true);
  });

  it("offers a Group Hidden from Agents unticked and unpickable, and the Groups below it, as the scope picker does", () => {
    show(
      pairingRequest({
        groups: [
          { id: "root", name: "Vault", path: "", depth: 0 },
          { id: "agents", name: "Agents", path: "Agents", depth: 1 },
          { id: "dev", name: "Dev", path: "Dev", depth: 1 },
          { id: "private", name: "Private", path: "Private", depth: 1 },
          { id: "bank", name: "Bank", path: "Private/Bank", depth: 2 },
        ],
        hiddenGroups: ["private"],
      }),
    );

    for (const name of ["Private", "Bank"]) {
      const box = screen.getByRole("checkbox", { name: new RegExp(`^${name}.*Hidden from Agents`) });
      expect(box.getAttribute("aria-checked")).toBe("false");
      expect((box as HTMLButtonElement).disabled).toBe(true);
    }
    expect(screen.getByText(/never the Recycle Bin or what is Hidden from Agents/)).toBeTruthy();
    expect(screen.getByRole("checkbox", { name: /^Dev/ }).getAttribute("aria-checked")).toBe("false");
  });

  it("says what Unattended covers in Connect's words: its own subgroup and the outermost Groups ticked, none hidden", () => {
    show(
      pairingRequest({
        groups: [
          { id: "root", name: "Vault", path: "", depth: 0 },
          { id: "agents", name: "Agents", path: "Agents", depth: 1 },
          { id: "dev", name: "Dev", path: "Dev", depth: 1 },
          { id: "ops", name: "Ops", path: "Ops", depth: 1 },
        ],
        hiddenGroups: ["ops"],
      }),
    );
    fireEvent.click(screen.getByRole("checkbox", { name: /^Dev/ }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Unattended" }));

    expect(screen.getByText(/A Standing approval on its own subgroup and on Dev, with no end date/).textContent).toBe(
      "A Standing approval on its own subgroup and on Dev, with no end date: it uses secrets there without asking you, except an Entry marked Always ask, and never reveals one. Shells and interpreters are left to the Default agent policy of Build server's Vault, which asks or denies: tick “Also shells and interpreters” to let them through.",
    );
    fireEvent.click(screen.getByRole("checkbox", { name: /shells and interpreters/ }));
    expect(screen.getByText(/A Standing approval on its own subgroup and on Dev, with no end date/).textContent).toMatch(/never reveals one\. Shells and interpreters too\.$/);
  });

  it("says no Standing approval goes on its own subgroup when the Agent group is Hidden from Agents", () => {
    show(pairingRequest({ hiddenGroups: ["agents"] }));
    fireEvent.click(screen.getByRole("checkbox", { name: "Unattended" }));

    expect(screen.getByText(/^No Standing approval, as its own subgroup is Hidden from Agents, and nothing else is chosen\.$/)).toBeTruthy();
  });

  it("denies with Escape, with no code", () => {
    show(pairingRequest());

    fireEvent.keyDown(document.activeElement ?? document.body, { key: "Escape" });

    expect(api.answerAgentPairingRequest).toHaveBeenCalledWith("h1", "r1", false, "", "", [], false, false);
  });

  it("can't be approved on a host whose Vault has no Agent group", () => {
    show(pairingRequest({ agentGroup: null }));
    act(() => vi.advanceTimersByTime(ARM_DELAY_MS));
    typeCode();

    expect(button(/^Approve/).disabled).toBe(true);
    expect(screen.getByText(/has no Agent group/)).toBeTruthy();
  });
});

describe("a captured sign-in", () => {
  const newEntry = { kind: "newEntry", vault: 0, group: null } as const;
  const update = { kind: "update", vault: 0, entry: "e1" } as const;
  const login = (changes: Partial<NonNullable<WorkspaceSnapshot["pendingLogin"]>> = {}) =>
    snapshot({
      pendingLogin: {
        id: 9,
        site: "shop.test",
        username: "",
        pairings: ["Chrome on my laptop"],
        asked: NOW / 1000,
        options: [
          { target: update, label: "Shop", detail: null, icon: null, depth: 1 },
          { target: newEntry, label: "Personal", detail: "Browser group", icon: null, depth: 1 },
        ],
        suggested: newEntry,
        ...changes,
      },
    });
  const field = (label: string) => screen.getByLabelText<HTMLInputElement>(label);

  it("is saved with the title and username the user gave it", async () => {
    show(login());
    expect(field("Title").value).toBe("shop.test");
    expect(field("Username").value).toBe("");

    fireEvent.change(field("Title"), { target: { value: "My shop" } });
    fireEvent.change(field("Username"), { target: { value: "carol@shop.test" } });
    await act(async () => fireEvent.click(button(/^Save/)));

    expect(api.saveLogin).toHaveBeenCalledWith(9, newEntry, {
      title: "My shop",
      username: "carol@shop.test",
    });
  });

  it("updates an Entry keeping its title, with the username the user gave it", async () => {
    show(login({ username: "carol", suggested: update }));
    expect(screen.queryByLabelText("Title")).toBeNull();

    fireEvent.change(field("Username"), { target: { value: "carol@shop.test" } });
    await act(async () => fireEvent.keyDown(field("Username"), { key: "Enter" }));

    expect(api.saveLogin).toHaveBeenCalledWith(9, update, { title: null, username: "carol@shop.test" });
  });

  it("leaves the arrows to the caret in a field, not to choosing where it goes", () => {
    show(login());

    fireEvent.keyDown(field("Username"), { key: "ArrowUp" });

    expect(screen.getByLabelText("Title")).toBeTruthy();
    const chosen = screen.getAllByRole("radio").filter((radio) => radio.getAttribute("aria-checked") === "true");
    expect(chosen).toHaveLength(1);
    expect(chosen[0]!.textContent).toContain("Personal");
  });
});
