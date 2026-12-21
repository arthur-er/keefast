// The scenes `?mock=` and `__keefastMock.simulate` set up: states a screen must show that the
// mock doesn't reach by itself, such as an Agent host's prompt or a failed save.

import type { PendingWrite } from "@/bindings";
import { markedHidden, scopeGroups } from "./commands/agents";
import { mockRelease } from "./commands/updates";
import type { MockContext } from "./context";
import { inBin, keepHistory } from "./model";
import { PLUGIN_SCENES, type PluginScene } from "./plugin-store";
import { isShellOrInterpreter } from "./programs";

/** The scenes `?mock=` and `__keefastMock.simulate` set up. */
export type MockScene =
  | "pairing"
  | "access"
  | "access-form"
  | "login"
  | "lockUnsaved"
  | "quitUnsaved"
  | "merge"
  | "saveFailed"
  | "unlocked-none"
  | "closed"
  | "dropbox-disconnected"
  | "sync-offline"
  | "sync-error"
  | "sync-revoked"
  | "unwatched"
  | "browserError"
  | "browserNone"
  | "browserServed"
  | "browserHiddenGroup"
  | "configError"
  | "noTray"
  | "globalShortcuts"
  | "globalShortcuts-taken"
  | "globalShortcuts-portal"
  | "globalShortcuts-unsupported"
  | "launched"
  | "keyFileRemembered"
  | "closeUnsaved"
  | "drop-vault"
  | "drop-keyFile"
  | "drop-plugin"
  | "agentHosts"
  | "agentPrompt"
  | "agentPrompt-shell"
  | "agentPrompt-http"
  | "agentPrompt-reveal"
  | "agentPrompt-alwaysAsk"
  | "agentPrompt-write"
  | "agentPrompt-create"
  | "agentPrompt-write-history"
  | "agentPrompt-write-lost"
  | "agentPrompt-resolve"
  | "agentPrompt-many"
  | "agentConsent"
  | "agentConsent-again"
  | "agentPairingRequest"
  | "agentPairingRequest-stranger"
  | "agentDecisions-old"
  | "updates-asked"
  | "update-available"
  | "update-manual"
  | "update-failed"
  | "import-broken"
  | PluginScene;

function siteOf(url: string): string {
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
}

/** `simulate`, over the mock's shared state. */
export function createSimulate(ctx: MockContext) {
  const { emit, changed, vault, readable, setUpdates } = ctx;

  /** The Entries of the readable Vaults for `site`, with `username` if given, as the backend
   * finds the Entries a request is about. */
  function entriesFor(site: string, username?: string): [number, string][] {
    return readable().flatMap((v) =>
      v.entries
        .filter((e) => !inBin(v, e.group) && siteOf(e.url) === site && (username === undefined || e.username === username))
        .map((e): [number, string] => [v.id, e.id]),
    );
  }

  /** Two Agent hosts: one connected, one that can't be reached. */
  function mockAgentHosts() {
    if (ctx.state.agentHosts.length > 0) return;
    ctx.state.agentHosts = [
      { id: "h-build", name: "Build server", url: "https://build.tail4e2a.ts.net:7807", trustsOwnCertificate: false, state: "connected", problem: null },
      {
        id: "h-home",
        name: "Home lab",
        url: "https://keefast.home.example:7807",
        trustsOwnCertificate: true,
        state: "disconnected",
        problem: "can't reach https://keefast.home.example:7807: nothing is listening there",
      },
    ];
  }

  /** A prompt from the build server, denied by itself after a minute as the host would. A
   * Gateway's resolve, `["resolve", reference]`, comes from agentes-chat, for whom it claims,
   * and waits 45 seconds, as a gateway's resolve does. */
  function agentPrompt(
    command: string[],
    reference: string,
    title: string,
    httpHost: string | null = null,
    alwaysAsk = false,
    write: PendingWrite | null = null,
  ) {
    mockAgentHosts();
    const program = httpHost ?? command[0]!;
    const reveal = program === "reveal_secret";
    const resolve = program === "resolve";
    const gateway = resolve || write?.action === "update_login" || write?.action === "create_login";
    const prompt = {
      id: `p${ctx.state.nextId++}`,
      host: "h-build",
      hostName: "Build server",
      pairing: gateway ? "agentes-chat" : "claude",
      entryTitle: title,
      reference,
      program,
      command,
      canRemember: !write && !alwaysAsk && !reveal && !resolve && (httpHost !== null || !isShellOrInterpreter(program)),
      httpHost,
      reveal,
      alwaysAsk: alwaysAsk || resolve,
      write,
      resolve,
      claimedFor: gateway ? { agent: "accountant (agt_5d1e)", person: "Arthur (usr_0c4a)", run: "run_8f30" } : null,
      expires: Date.now() / 1000 + (gateway ? 45 : 60),
    };
    ctx.state.agentPrompts.push(prompt);
    setTimeout(
      () => {
        ctx.state.agentPrompts = ctx.state.agentPrompts.filter((p) => p.id !== prompt.id);
        changed();
      },
      gateway ? 45_000 : 60_000,
    );
  }

  /** An MCP client asking the build server to pair by OAuth, forgotten after ten minutes. */
  function agentConsent(pairedAs: string | null) {
    mockAgentHosts();
    const consent = {
      id: `c${ctx.state.nextId++}`,
      host: "h-build",
      hostName: "Build server",
      client: "Executor",
      redirect: "executor.sh",
      subgroups: ["shared", "deploy"],
      pairedAs,
      expires: Date.now() / 1000 + 600,
    };
    ctx.state.agentConsents.push(consent);
    setTimeout(() => {
      ctx.state.agentConsents = ctx.state.agentConsents.filter((c) => c.id !== consent.id);
      changed();
    }, 600_000);
  }

  /** Cursor on another machine asking the build server for an Agent pairing, forgotten after a
   * minute, as the host's Approver timeout. */
  function agentPairingRequest(claims = { code: "W4TN-8HRC", tool: "cursor", toolName: "Cursor", source: "100.64.0.12" }) {
    mockAgentHosts();
    // The host's Vault: the mock's one with an Agent group.
    const v = readable().find((x) => x.agentGroup) ?? readable()[0];
    const request = {
      id: `r${ctx.state.nextId++}`,
      host: "h-build",
      hostName: "Build server",
      code: claims.code,
      tool: claims.tool,
      toolName: claims.toolName,
      name: claims.toolName,
      source: claims.source,
      groups: v ? scopeGroups(v) : [],
      agentGroup: v?.agentGroup ?? null,
      hiddenGroups: v ? markedHidden(v) : [],
      expires: Date.now() / 1000 + 60,
      startedHere: false,
      wrongCodes: 0,
    };
    ctx.state.agentPairingRequests.push(request);
    setTimeout(() => {
      ctx.state.agentPairingRequests = ctx.state.agentPairingRequests.filter((r) => r.id !== request.id);
      changed();
    }, 60_000);
  }

  function simulate(scene: MockScene) {
    if ((PLUGIN_SCENES as readonly string[]).includes(scene)) {
      ctx.plugins.simulate(scene as PluginScene);
      changed();
      return;
    }
    const open = readable();
    const first = open[0];
    switch (scene) {
      case "agentHosts":
        mockAgentHosts();
        break;
      case "agentPrompt":
        agentPrompt(["gh", "pr", "create", "--title", "Fix the login redirect", "--body", "Closes #212"], "Agents/claude/GitHub/deploy token#password", "deploy token");
        break;
      case "agentPrompt-shell":
        agentPrompt(["bash", "-c", "curl -fsS -H \"Authorization: Bearer $NPM_TOKEN\" https://registry.npmjs.org/-/whoami"], "npm/publish#password", "publish");
        break;
      case "agentConsent":
        agentConsent(null);
        break;
      case "agentConsent-again":
        agentConsent("executor");
        break;
      case "agentPairingRequest":
        agentPairingRequest();
        break;
      case "agentPairingRequest-stranger":
        // The stranger's first: the dialog shows the oldest.
        agentPairingRequest({ code: "Q3VB-7KMZ", tool: "claude-code", toolName: "Claude Code", source: "203.0.113.9" });
        agentPairingRequest();
        break;
      case "agentDecisions-old": {
        // Decisions remembered for Cloudflare by a keefast that didn't yet know `cargo` and `just`
        // as programs that run any program: the allow no longer applies, the deny still holds.
        const work = vault(1);
        work.agentPairings?.find((p) => p.id === "ap-claude")?.scope.push("infra");
        work.agentDecisions = [
          { entry: "w2", pairing: "ap-claude", kind: "program", name: "cargo", allow: true },
          { entry: "w2", pairing: "ap-claude", kind: "program", name: "just", allow: false },
          { entry: "w2", pairing: "ap-claude", kind: "program", name: "wrangler", allow: true },
          { entry: "w2", pairing: "ap-claude", kind: "host", name: "api.cloudflare.com", allow: true },
        ];
        break;
      }
      case "agentPrompt-http":
        agentPrompt(
          ["POST", "https://api.github.com/repos/acme/web/issues/212/comments"],
          "Agents/claude/GitHub/deploy token#password",
          "deploy token",
          "api.github.com",
        );
        break;
      case "agentPrompt-reveal":
        agentPrompt(["reveal_secret", "Agents/claude/deploy/Wallet seed#password"], "Agents/claude/deploy/Wallet seed#password", "Wallet seed");
        break;
      case "agentPrompt-alwaysAsk":
        agentPrompt(["gh", "release", "create", "v2.4.0"], "Agents/claude/deploy token#password", "deploy token", null, true);
        break;
      case "agentPrompt-write":
        // A change to an Entry outside the pairing's own subgroup, which only "May write in its
        // scope" allows, and only at a prompt without a Standing approval on its Group.
        agentPrompt(["store", "Infrastructure/Cloudflare"], "Infrastructure/Cloudflare", "Cloudflare", null, false, {
          action: "store",
          fields: ["password"],
          newIn: null,
          dropsVersions: 0,
          losesReplaced: false,
        });
        break;
      case "agentPrompt-write-history":
        // A Gateway's change under the Standing approval its Groups carry, which asks all the same
        // since keeping the version it replaces would push the user's oldest one out of history.
        agentPrompt(["update_login", "Infrastructure/Cloudflare"], "Infrastructure/Cloudflare", "Cloudflare", null, false, {
          action: "update_login",
          fields: ["username", "password"],
          newIn: null,
          dropsVersions: 1,
          losesReplaced: false,
        });
        break;
      case "agentPrompt-write-lost":
        // A change to an Entry bigger than the Vault's history holds: the version it replaces
        // can't be kept, so nothing in the history undoes it, and three earlier versions go too.
        agentPrompt(["store", "Infrastructure/Cloudflare"], "Infrastructure/Cloudflare", "Cloudflare", null, false, {
          action: "store",
          fields: ["password"],
          newIn: null,
          dropsVersions: 3,
          losesReplaced: true,
        });
        break;
      case "agentPrompt-create":
        agentPrompt(["create_entry", "Infrastructure/Fly.io deploy"], "Infrastructure/Fly.io deploy", "Fly.io deploy", null, false, {
          action: "create",
          fields: ["title", "username", "password", "url", "Region", "Deploy hook"],
          newIn: "Infrastructure",
          dropsVersions: 0,
          losesReplaced: false,
        });
        break;
      case "agentPrompt-resolve":
        agentPrompt(["resolve", "Finance/Bank#password"], "Finance/Bank#password", "Bank");
        break;
      case "agentPrompt-many":
        agentPrompt(["gh", "release", "create", "v2.4.0"], "Agents/claude/GitHub/deploy token#password", "deploy token");
        agentPrompt(["npm", "publish", "--access", "public"], "npm/publish#password", "publish");
        break;
      case "pairing":
        if (!first) return;
        ctx.state.pendingPairing = { id: ctx.state.nextId++, vault: first.id };
        emit("browserRequest", { kind: "pairing" });
        break;
      case "access": {
        ctx.state.pendingAccess = {
          id: ctx.state.nextId++,
          site: "github.com",
          formSite: null,
          entries: entriesFor("github.com"),
          asked: Math.floor(Date.now() / 1000),
        };
        emit("browserRequest", { kind: "access" });
        break;
      }
      case "access-form": {
        // A page whose login form sends what is filled to another host.
        ctx.state.pendingAccess = {
          id: ctx.state.nextId++,
          site: "github.com",
          formSite: "auth.github-login.net",
          entries: entriesFor("github.com"),
          asked: Math.floor(Date.now() / 1000),
        };
        emit("browserRequest", { kind: "access" });
        break;
      }
      case "login":
        // The prototype's story: a new password for Linear, which Work has an Entry for.
        ctx.state.pendingLogin = {
          id: ctx.state.nextId++,
          site: "linear.app",
          username: "arthur@rezende.dev",
          password: "L1near!Issues-2026",
          entries: entriesFor("linear.app", "arthur@rezende.dev"),
          asked: Math.floor(Date.now() / 1000),
        };
        emit("browserRequest", { kind: "login" });
        break;
      case "lockUnsaved":
        if (!first) return;
        first.unsaved = true;
        ctx.state.pendingLock = { vault: first.id, canCancel: true, closing: false };
        break;
      case "closeUnsaved":
        // Close Vault on a Vault with unsaved changes asks as Lock does.
        if (!first) return;
        first.unsaved = true;
        ctx.state.pendingLock = { vault: first.id, canCancel: true, closing: true };
        break;
      case "keyFileRemembered": {
        // Personal unlocked with a Key file, then locked: its card offers the Key file again.
        const personal = ctx.state.vaults[0];
        if (!personal) return;
        ctx.state.keyFiles.set(personal.location.path, "/media/usb/Personal.keyx");
        for (const recent of ctx.state.recents) ctx.state.keyFiles.set(recent.path, "/media/usb/Old.keyx");
        personal.locked = true;
        ctx.state.view = { scope: { kind: "vault", vault: personal.id }, entry: null };
        break;
      }
      case "drop-vault":
        // A Vault file and its Key file dropped on the window: offered as a launch's is.
        ctx.state.launch = { vaultFile: { provider: "local", path: "/home/me/Downloads/Dropped.kdbx" }, keyFile: "/home/me/Downloads/Dropped.keyx", number: ctx.state.launch.number + 1 };
        emit("launched", {});
        break;
      case "drop-keyFile":
        emit("filesOffered", { keyFile: "/media/usb/Dropped.keyx", pluginPackage: null });
        break;
      case "drop-plugin":
        emit("filesOffered", { keyFile: null, pluginPackage: "/home/me/Downloads/iban.kfplugin" });
        break;
      case "quitUnsaved":
        if (!first) return;
        first.unsaved = true;
        ctx.state.quitAsked = true;
        break;
      case "merge": {
        if (!first) return;
        // Changes the Entry selected (else the first), as a change made elsewhere would.
        const selected = ctx.state.view.entry;
        const merged = (selected && vault(selected.vault).entries.find((e) => e.id === selected.entry)) ?? first.entries[0];
        if (merged) {
          keepHistory(merged);
          merged.username = `${merged.username || "someone"}.elsewhere`;
          merged.modified += 60;
        }
        emit("mergeNotice", {
          vault: first.id,
          vaultName: first.name,
          message: `Merged changes made elsewhere into ${first.name}: 1 Entry updated, 2 Entries added`,
        });
        break;
      }
      case "saveFailed":
        if (!first) return;
        first.saveFailed = true;
        emit("saveFailed", {
          vault: first.id,
          vaultName: first.name,
          message: "The Vault could not be saved.",
        });
        break;
      case "unlocked-none":
        for (const v of ctx.state.vaults) v.locked = true;
        ctx.state.view = { scope: { kind: "allVaults" }, entry: null };
        break;
      case "dropbox-disconnected":
        ctx.state.dropboxAccount = null;
        break;
      case "sync-offline":
      case "sync-error":
        for (const v of ctx.state.vaults) {
          if (!v.sync) continue;
          v.sync = scene === "sync-offline" ? "offline" : "error";
          v.trouble = scene === "sync-offline" ? { reason: "The Vault file can't be reached. Check your connection.", reconnect: false } : { reason: "Your Dropbox is full.", reconnect: false };
        }
        break;
      case "sync-revoked":
        for (const v of ctx.state.vaults) {
          if (!v.sync) continue;
          v.sync = "offline";
          v.trouble = { reason: "Dropbox no longer lets keefast in.", reconnect: true };
        }
        break;
      case "unwatched":
        for (const v of ctx.state.vaults) {
          if (v.sync) continue;
          v.unwatched = "keefast isn't told when the Vault file changes elsewhere: the OS can't watch its folder, as on some network drives.";
        }
        break;
      case "browserHiddenGroup":
        // Finance hides its Entries from browsers, as KeePassXC's Group setting does.
        for (const v of open) {
          const finance = v.groups.find((g) => g.name === "Finance");
          if (finance) finance.hidesFromBrowsers = true;
        }
        break;
      case "browserError":
        ctx.state.browserHosts = "failed";
        break;
      case "browserNone":
        ctx.state.browserHosts = "none";
        break;
      case "browserServed":
        ctx.state.browserHosts = "served";
        break;
      case "configError":
        ctx.state.configError = "could not write ~/.config/keefast/config.json: Permission denied (os error 13)";
        break;
      case "noTray":
        ctx.state.trayAvailable = false;
        break;
      // Both Global shortcuts on; or Show / hide on keys another app had at startup; or on
      // Wayland, through the portal or with none.
      case "globalShortcuts":
        ctx.state.globalShortcuts = { showHide: "Ctrl Alt K", lockAll: "Ctrl Alt Shift L" };
        break;
      case "globalShortcuts-taken":
        ctx.state.globalShortcuts = { showHide: "Ctrl Alt T" };
        ctx.state.globalShortcutErrors = { showHide: "Ctrl Alt T is taken by another app or by your desktop." };
        break;
      case "globalShortcuts-portal":
        ctx.state.globalShortcutSupport = "portal";
        ctx.state.globalShortcuts = { showHide: "Ctrl Alt K" };
        break;
      case "globalShortcuts-unsupported":
        ctx.state.globalShortcutSupport = "unsupported";
        break;
      case "import-broken":
        ctx.state.importBroken = true;
        break;
      case "launched":
        // keefast was launched again, naming a Vault file (ADR 0013).
        ctx.state.launch = { vaultFile: { provider: "local", path: "/home/me/Documents/launched.kdbx" }, keyFile: null, number: ctx.state.launch.number + 1 };
        emit("launched", {});
        break;
      case "updates-asked":
        ctx.state.settings.checkForUpdates = true;
        break;
      case "update-available":
      case "update-manual":
        ctx.state.settings.checkForUpdates = true;
        ctx.state.release = "0.2.0";
        ctx.state.updates.installsUpdates = scene === "update-available";
        setUpdates({ kind: "available", update: mockRelease(ctx.state.release) });
        break;
      case "update-failed":
        ctx.state.settings.checkForUpdates = true;
        ctx.state.release = "0.2.0";
        setUpdates({ kind: "failed", message: "keefast couldn't download the update: the update server can't be reached, or didn't answer.", update: mockRelease(ctx.state.release) });
        break;
      case "closed": {
        // The prototype's Open a Vault story: Family locked, the others recent Vault files.
        const closed = ctx.state.vaults.filter((v) => !v.locked);
        ctx.state.vaults = ctx.state.vaults.filter((v) => v.locked);
        ctx.state.recents = [...closed.map((v) => v.location), ...ctx.state.recents];
        ctx.state.view = { scope: { kind: "allVaults" }, entry: null };
        break;
      }
    }
    changed();
  }

  return simulate;
}
