import { describe, expect, it } from "vitest";

import type { GroupNode, LoginOption, WorkspaceSnapshot } from "@/bindings";

import {
  commandLine,
  contentsLine,
  countdown,
  findGroup,
  formatCode,
  frontRequest,
  oneLine,
  requestKey,
  sameTarget,
  secondsLeft,
  splitNewGroup,
  splitOrigin,
  stepTarget,
} from "./logic";

type Pending = Partial<Pick<WorkspaceSnapshot, "pendingQuit" | "pendingLock" | "pendingPairing" | "pendingAccess" | "pendingLogin" | "pendingAgentPrompt" | "pendingAgentConsent" | "pendingAgentPairingRequest">>;
const none: Pending = {
  pendingQuit: null,
  pendingLock: null,
  pendingPairing: null,
  pendingAccess: null,
  pendingLogin: null,
  pendingAgentPrompt: null,
  pendingAgentConsent: null,
  pendingAgentPairingRequest: null,
};
const snapshot = (pending: Pending) => ({ ...none, ...pending }) as unknown as WorkspaceSnapshot;

const lock = { vault: 2, vaultName: "Work", canCancel: true, closing: false };
const quit = { vaults: [{ vault: 2, vaultName: "Work" }], draft: null };
const pairing = { id: 7, vault: 0, vaultName: "Personal" };
const access = {
  id: 8,
  site: "github.com",
  origin: "https://github.com",
  formSite: null,
  formOrigin: null,
  entries: [],
  pairings: [],
  asked: 0,
};
const login = {
  id: 9,
  site: "linear.app",
  username: "arthur",
  options: [],
  suggested: { kind: "newEntry" as const, vault: 0, group: null },
  pairings: [],
  asked: 0,
};

const agent = {
  id: "5f1c",
  host: "h1",
  hostName: "Build server",
  pairing: "claude",
  entryTitle: "deploy token",
  reference: "claude/GitHub/deploy token#password",
  program: "gh",
  command: ["gh", "auth", "status"],
  canRemember: true,
  httpHost: null,
  reveal: false,
  alwaysAsk: false,
  write: null,
  resolve: false,
  claimedFor: null,
  expires: 1_900_000_060,
  more: 0,
};

const consent = {
  id: "c1",
  host: "h1",
  hostName: "Build server",
  client: "Executor",
  redirect: "executor.sh",
  subgroups: ["shared"],
  pairedAs: null,
  expires: 1_900_000_600,
  more: 0,
};

const pairingRequest = {
  id: "r1",
  host: "h1",
  hostName: "Build server",
  tool: "cursor",
  toolName: "Cursor",
  name: "Cursor",
  source: "192.0.2.7",
  groups: [],
  agentGroup: null,
  hiddenGroups: [],
  expires: 1_900_000_060,
  more: 0,
  startedHere: false,
};

describe("countdown", () => {
  it("shows minutes and seconds left, counting down to 0:00", () => {
    expect(countdown(60)).toBe("1:00");
    expect(countdown(59.2)).toBe("1:00");
    expect(countdown(65)).toBe("1:05");
    expect(countdown(9)).toBe("0:09");
    expect(countdown(-3)).toBe("0:00");
  });
});

describe("frontRequest", () => {
  it("asks about quitting with unsaved changes before anything else, a lock waiting included", () => {
    expect(frontRequest(snapshot({ pendingQuit: quit, pendingLock: lock, pendingAgentPrompt: agent, pendingPairing: pairing }))?.kind).toBe("quit");
    expect(requestKey(frontRequest(snapshot({ pendingQuit: quit }))!)).toBe("quit");
  });

  it("asks an MCP client's OAuth consent after an Agent host's prompt and before browser requests", () => {
    expect(frontRequest(snapshot({ pendingAgentPrompt: agent, pendingAgentConsent: consent }))?.kind).toBe("agent");
    expect(frontRequest(snapshot({ pendingPairing: pairing, pendingAgentConsent: consent }))?.kind).toBe("agentConsent");
    expect(requestKey(frontRequest(snapshot({ pendingAgentConsent: consent }))!)).toBe("consent-h1-c1");
  });

  it("asks a tool's pairing request after an Agent host's prompt and before an OAuth consent, as it expires sooner", () => {
    expect(frontRequest(snapshot({ pendingAgentPrompt: agent, pendingAgentPairingRequest: pairingRequest }))?.kind).toBe("agent");
    expect(frontRequest(snapshot({ pendingAgentConsent: consent, pendingPairing: pairing, pendingAgentPairingRequest: pairingRequest }))?.kind).toBe(
      "agentPairingRequest",
    );
    expect(requestKey(frontRequest(snapshot({ pendingAgentPairingRequest: pairingRequest }))!)).toBe("pairing-request-h1-r1");
  });

  it("asks an Agent host's prompt after a lock and before browser requests, since it times out", () => {
    expect(frontRequest(snapshot({ pendingLock: lock, pendingAgentPrompt: agent }))?.kind).toBe("lock");
    expect(frontRequest(snapshot({ pendingPairing: pairing, pendingAccess: access, pendingAgentPrompt: agent }))?.kind).toBe("agent");
    expect(requestKey(frontRequest(snapshot({ pendingAgentPrompt: agent }))!)).toBe("agent-h1-5f1c");
  });

  it("asks a lock first, then Pairing, Access and login requests in that order", () => {
    expect(frontRequest(snapshot({ pendingLock: lock, pendingPairing: pairing, pendingAccess: access, pendingLogin: login }))?.kind).toBe("lock");
    expect(frontRequest(snapshot({ pendingPairing: pairing, pendingAccess: access, pendingLogin: login }))?.kind).toBe("pairing");
    expect(frontRequest(snapshot({ pendingAccess: access, pendingLogin: login }))?.kind).toBe("access");
    expect(frontRequest(snapshot({ pendingLogin: login }))?.kind).toBe("login");
    expect(frontRequest(snapshot({}))).toBeNull();
    expect(frontRequest(undefined)).toBeNull();
  });

  it("tells requests apart by kind and number", () => {
    expect(requestKey(frontRequest(snapshot({ pendingAccess: access }))!)).toBe("access-8");
    expect(requestKey(frontRequest(snapshot({ pendingAccess: { ...access, id: 10 } }))!)).toBe("access-10");
    expect(requestKey(frontRequest(snapshot({ pendingLock: lock }))!)).toBe("lock-2");
  });
});

describe("a captured login's places", () => {
  const options: LoginOption[] = [
    { target: null, label: "Update an existing Entry", detail: null, icon: null, depth: 0 },
    { target: { kind: "update", vault: 1, entry: "w5" }, label: "Linear · arthur", detail: "Work", icon: null, depth: 1 },
    { target: null, label: "Save as a new Entry in", detail: null, icon: null, depth: 0 },
    { target: { kind: "newEntry", vault: 0, group: "root" }, label: "Personal", detail: null, icon: null, depth: 1 },
    { target: { kind: "newEntry", vault: 0, group: null }, label: "Browser (new Group)", detail: "Browser group", icon: null, depth: 2 },
  ];

  it("moves through the places, skipping headings and stopping at the ends", () => {
    const update = options[1]!.target!;
    expect(stepTarget(options, update, 1)).toEqual(options[3]!.target);
    expect(stepTarget(options, options[3]!.target!, 1)).toEqual(options[4]!.target);
    expect(stepTarget(options, options[4]!.target!, 1)).toEqual(options[4]!.target);
    expect(stepTarget(options, update, -1)).toEqual(update);
  });

  it("starts from the first place when the chosen one isn't listed", () => {
    expect(stepTarget(options, { kind: "update", vault: 3, entry: "x" }, 1)).toEqual(options[1]!.target);
  });

  it("compares places by what they are", () => {
    expect(sameTarget({ kind: "newEntry", vault: 0, group: null }, { kind: "newEntry", vault: 0, group: null })).toBe(true);
    expect(sameTarget({ kind: "newEntry", vault: 0, group: null }, { kind: "newEntry", vault: 1, group: null })).toBe(false);
    expect(sameTarget({ kind: "update", vault: 0, entry: "a" }, { kind: "newEntry", vault: 0, group: "a" })).toBe(false);
  });

  it("sets the Browser group to be made apart from its name", () => {
    expect(splitNewGroup("Browser (new Group)")).toEqual({ name: "Browser", isNew: true });
    expect(splitNewGroup("SaaS")).toEqual({ name: "SaaS", isNew: false });
  });
});

describe("a Group to delete", () => {
  const node = (id: string, totalEntries: number, children: GroupNode[] = []): GroupNode => ({
    id,
    name: id,
    entryCount: 0,
    totalEntries,
    isRecycleBin: false,
    inRecycleBin: false,
    isBrowserGroup: false,
    icon: { kind: "standard", number: 48 },
    children,
  });
  const tree = node("root", 9, [node("old", 6, [node("older", 2, [node("oldest", 0)])]), node("empty", 0)]);

  it("is found anywhere in the tree", () => {
    expect(findGroup(tree, "oldest")?.id).toBe("oldest");
    expect(findGroup(tree, "missing")).toBeNull();
  });

  it("says what is in it", () => {
    expect(contentsLine(findGroup(tree, "old")!)).toBe("6 Entries and 2 Groups inside");
    expect(contentsLine(findGroup(tree, "older")!)).toBe("2 Entries and 1 Group inside");
    expect(contentsLine(findGroup(tree, "empty")!)).toBe("Empty");
  });
});

describe("splitOrigin", () => {
  it("splits off the scheme to mute it", () => {
    expect(splitOrigin("https://github.com")).toEqual({ scheme: "https://", rest: "github.com" });
    expect(splitOrigin("http://example.com:8080")).toEqual({ scheme: "http://", rest: "example.com:8080" });
    expect(splitOrigin("github.com")).toEqual({ scheme: "", rest: "github.com" });
  });
});

describe("an Agent's prompt", () => {
  it("shows the command line whole, quoting what a shell would split or expand", () => {
    expect(commandLine(["gh", "auth", "status"])).toBe("gh auth status");
    expect(commandLine(["bash", "-c", "echo $TOKEN | base64"])).toBe("bash -c 'echo $TOKEN | base64'");
    expect(commandLine(["printf", "it's", ""])).toBe("printf 'it'\\''s' ''");
  });

  it("counts down whole seconds and stops at none", () => {
    expect(secondsLeft(1_900_000_060, 1_900_000_000)).toBe(60);
    expect(secondsLeft(1_900_000_060, 1_900_000_059.2)).toBe(1);
    expect(secondsLeft(1_900_000_060, 1_900_000_070)).toBe(0);
  });
});

describe("oneLine", () => {
  it("keeps short printable text as it is", () => {
    expect(oneLine("Infra/Cloudflare")).toBe("Infra/Cloudflare");
  });

  it("turns line breaks, control and bidi characters into single spaces", () => {
    expect(oneLine("deploy\n\ttoken\u202e\u2028x")).toBe("deploy token x");
    expect(oneLine("  a   b  ")).toBe("a b");
  });

  it("cuts long text with an ellipsis", () => {
    expect(oneLine("x".repeat(100), 10)).toBe("x".repeat(9) + "…");
    expect(oneLine("x".repeat(10), 10)).toBe("x".repeat(10));
  });
});

describe("formatCode", () => {
  it("shows a typed consent code in capitals, dashed after four letters, and no longer than eight", () => {
    expect(formatCode("abcd")).toBe("ABCD");
    expect(formatCode("abcde")).toBe("ABCD-E");
    expect(formatCode(" ab-cd efgh xyz")).toBe("ABCD-EFGH");
  });
});
