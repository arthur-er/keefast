// Browser requests & confirms A: what waits for the user's answer, as centred dialogs over
// everything (the command palette closes; other overlays wait under them). One at a time: quitting
// with unsaved changes, else a Vault locking with unsaved changes, else an Agent host's prompt,
// else a tool on another machine asking an Agent host for a pairing, else an MCP client pairing
// with an Agent host by OAuth, else a Pairing request, an Access
// request, a captured login, in the order the GPUI app asked them. The backend brings keefast to
// the front when a browser or an Agent host asks, and when quitting waits for an answer.

import { type KeyboardEvent, useEffect, useRef, useState } from "react";
import {
  Bot,
  CircleAlert,
  Eye,
  Plug,
  Folder,
  FolderPlus,
  Globe,
  Info,
  KeyRound,
  Link2,
  Lock,
  PencilLine,
  LockOpen,
  LogOut,
  Shield,
  Timer,
  TriangleAlert,
  Waypoints,
} from "lucide-react";

import { api, errorMessage } from "@/api";
import type { AskedEntry, GroupId, LoginOption, LoginTarget, VaultSummary, WorkspaceSnapshot } from "@/bindings";
import { useEntry, useVaultSettings, useWorkspace } from "@/api/queries";
import { Button, Check, GroupIcon, toast } from "@/kit";
import { timeAgo } from "@/lib/format";
import { useNow } from "@/lib/now";
import { cn } from "@/lib/utils";
import { unattendedCoversText } from "@/screens/settings/ConnectAiTool";
import { ScopePicker } from "@/screens/settings/PairingScope";
import { EntryAvatar } from "@/screens/vault-browser/EntryList";
import { useShell } from "@/shell/state";
import { vaultIcon } from "@/shell/vaultStatus";

import { claimParts } from "@/screens/settings/activity";

import { DialogFrame, Kicker, Tile } from "./DialogFrame";
import {
  commandLine,
  countdown,
  formatCode,
  type FrontRequest,
  frontRequest,
  normaliseCode,
  oneLine,
  requestKey,
  sameTarget,
  secondsLeft,
  splitNewGroup,
  splitOrigin,
  stepTarget,
} from "./logic";

import "./dialogs.css";

export function RequestDialogs({ snapshot }: { snapshot: WorkspaceSnapshot }) {
  const request = frontRequest(snapshot);
  const key = request && requestKey(request);
  const { state, actions } = useShell();
  const palette = state.overlay?.kind === "palette";
  useEffect(() => {
    // The request is answered first; the palette doesn't wait under it.
    if (key && palette) actions.closeOverlay();
  }, [key, palette, actions]);
  if (!request) return null;
  return <RequestDialog key={key} request={request} vaults={snapshot.vaults} />;
}

function RequestDialog({ request, vaults }: { request: FrontRequest; vaults: VaultSummary[] }) {
  switch (request.kind) {
    case "quit":
      return <QuitDialog quit={request.quit} vaults={vaults} />;
    case "lock":
      return <LockDialog lock={request.lock} vault={vaults.find((vault) => vault.id === request.lock.vault)} />;
    case "pairing":
      return <PairingDialog pairing={request.pairing} />;
    case "access":
      return <AccessDialog access={request.access} />;
    case "login":
      return <LoginDialog login={request.login} />;
    case "agent":
      return request.prompt.write ? <AgentWriteDialog prompt={request.prompt} /> : <AgentPromptDialog prompt={request.prompt} />;
    case "agentPairingRequest":
      return <AgentPairingRequestDialog request={request.request} />;
    case "agentConsent":
      return <AgentConsentDialog consent={request.consent} />;
  }
}

const fail = (error: unknown) => toast(errorMessage(error), { icon: "error" });

/** How long Allow and Pair wait after their dialog shows before they can be pressed, so a click
 * or keystroke meant for another window can't answer a request that just appeared. */
export const ARM_DELAY_MS = 700;

/** Whether the dialog has shown for `ARM_DELAY_MS`. Each request gets a fresh dialog, so a new
 * request waits again. */
function useArmed(): boolean {
  const [armed, setArmed] = useState(false);
  useEffect(() => {
    const timer = setTimeout(() => setArmed(true), ARM_DELAY_MS);
    return () => clearTimeout(timer);
  }, []);
  return armed;
}

/** Who asks and when, above the title: "Chrome on my laptop · Browser request · just now". The
 * browser is named by its Pairings, as the user named it when pairing. */
function RequestKicker({ pairings, what, asked }: { pairings: string[]; what: string; asked: number }) {
  const now = useNow();
  const parts = [
    ...(pairings.length > 0 ? [pairings.join(", ")] : []),
    what,
    timeAgo(asked, now),
  ];
  return <Kicker icon={<Globe />}>{parts}</Kicker>;
}

/** Save, Discard or (when the user asked for the lock) Cancel. Enter saves; Escape cancels when it
 * may. Closing a Vault asks the same, in its own words. */
function LockDialog({ lock, vault }: { lock: NonNullable<WorkspaceSnapshot["pendingLock"]>; vault?: VaultSummary }) {
  const [busy, setBusy] = useState(false);
  const answer = (choice: "save" | "discard" | "cancel") => {
    setBusy(true);
    api
      .answerLock(lock.vault, choice)
      .catch(fail)
      .finally(() => setBusy(false));
  };
  const Icon = vault ? vaultIcon({ ...vault, state: "unlocked" }) : Lock;
  return (
    <DialogFrame
      role="alertdialog"
      width={440}
      tight
      lead={<Tile tone="warn">{lock.canCancel ? <Lock /> : <Timer />}</Tile>}
      title={`“${lock.vaultName}” has unsaved changes. Save them before ${lock.closing ? "closing" : "locking"}?`}
      description={
        lock.canCancel
          ? "Discarding loses them."
          : "keefast is locking, and the Vault stays hidden until you choose. Discarding loses the changes."
      }
      onEscape={lock.canCancel ? () => answer("cancel") : undefined}
      actions={
        <>
          <Button variant="dangerGhost" className="mr-auto" disabled={busy} onClick={() => answer("discard")}>
            Discard
          </Button>
          {lock.canCancel && (
            <Button disabled={busy} onClick={() => answer("cancel")} shortcut="Esc">
              Cancel
            </Button>
          )}
          <Button variant="primary" disabled={busy} autoFocus onClick={() => answer("save")} shortcut="↵">
            {lock.closing ? "Save and close" : "Save and lock"}
          </Button>
        </>
      }
    >
      <div className="dg-subject">
        <span className="dg-gico">
          <Icon />
        </span>
        <div className="min-w-0">
          <div className="t truncate">{lock.vaultName}</div>
          {vault && <div className="u truncate">{vault.location.description}</div>}
        </div>
        <span className="badge warn">Unsaved</span>
      </div>
    </DialogFrame>
  );
}

/** Quitting with unsaved changes, as the lock asks: Save, Discard or Cancel. Enter saves and
 * quits; Escape cancels. A save that fails keeps keefast running and asks again.
 *
 * The Entry editor's draft is asked about in the same question (#249): alone, as the editor asks
 * before it drops it (Discard and quit, or Keep editing); beside unsaved Vaults, saying Save and
 * quit loses it, since only the editor's Done saves it. Either way Enter keeps editing. */
function QuitDialog({ quit, vaults }: { quit: NonNullable<WorkspaceSnapshot["pendingQuit"]>; vaults: VaultSummary[] }) {
  const [busy, setBusy] = useState(false);
  const answer = (choice: "save" | "discard" | "cancel") => {
    setBusy(true);
    api
      .answerQuit(choice)
      .catch(fail)
      .finally(() => setBusy(false));
  };
  const { draft } = quit;
  if (quit.vaults.length === 0 && draft !== null) {
    return (
      <DialogFrame
        role="alertdialog"
        width={440}
        tight
        lead={
          <Tile tone="warn">
            <LogOut />
          </Tile>
        }
        title={draft ? `Discard your changes to “${draft}” and quit?` : "Discard the new Entry and quit?"}
        description="They haven't been saved. Keep editing to save them with Done."
        onEscape={() => answer("cancel")}
        actions={
          <>
            <Button variant="dangerGhost" className="mr-auto" disabled={busy} onClick={() => answer("discard")}>
              Discard and quit
            </Button>
            <Button disabled={busy} autoFocus onClick={() => answer("cancel")} shortcut="Esc">
              Keep editing
            </Button>
          </>
        }
      />
    );
  }
  const [only] = quit.vaults;
  const title =
    quit.vaults.length === 1 && only
      ? `“${only.vaultName}” has unsaved changes. Save them before quitting?`
      : `${quit.vaults.length} Vaults have unsaved changes. Save them before quitting?`;
  const draftNote =
    draft === null
      ? ""
      : draft
        ? ` Your changes to “${draft}” in the Entry editor aren't in a Vault yet: quitting loses them either way.`
        : " The new Entry in the Entry editor isn't in a Vault yet: quitting loses it either way.";
  return (
    <DialogFrame
      role="alertdialog"
      width={440}
      tight
      lead={
        <Tile tone="warn">
          <LogOut />
        </Tile>
      }
      title={title}
      description={`Discarding loses them.${draftNote}`}
      onEscape={() => answer("cancel")}
      actions={
        <>
          <Button variant="dangerGhost" className="mr-auto" disabled={busy} onClick={() => answer("discard")}>
            Discard
          </Button>
          <Button disabled={busy} autoFocus={draft !== null} onClick={() => answer("cancel")} shortcut="Esc">
            {draft === null ? "Cancel" : "Keep editing"}
          </Button>
          <Button variant="primary" disabled={busy} autoFocus={draft === null} onClick={() => answer("save")} shortcut={draft === null ? "↵" : undefined}>
            Save and quit
          </Button>
        </>
      }
    >
      {quit.vaults.map((unsaved) => {
        const vault = vaults.find((summary) => summary.id === unsaved.vault);
        const Icon = vault ? vaultIcon({ ...vault, state: "unlocked" }) : Lock;
        return (
          <div key={unsaved.vault} className="dg-subject">
            <span className="dg-gico">
              <Icon />
            </span>
            <div className="min-w-0">
              <div className="t truncate">{unsaved.vaultName}</div>
              {vault && <div className="u truncate">{vault.location.description}</div>}
            </div>
            <span className="badge warn">Unsaved</span>
          </div>
        );
      })}
    </DialogFrame>
  );
}

/** Names the browser, or turns it down. Enter pairs, Escape denies. While an answer is on its way,
 * neither button answers again. */
function PairingDialog({ pairing }: { pairing: NonNullable<WorkspaceSnapshot["pendingPairing"]> }) {
  const [name, setName] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const known = useVaultSettings(pairing.vault).data?.pairings ?? [];
  const field = useRef<HTMLInputElement>(null);
  const armed = useArmed();
  const approve = async () => {
    if (!armed || busy) return;
    setBusy(true);
    try {
      await api.approvePairing(pairing.id, name);
      toast(
        <>
          Paired <b>{name.trim()}</b> with “{pairing.vaultName}”
        </>,
        { icon: Link2 },
      );
    } catch (failure) {
      setError(errorMessage(failure));
      field.current?.focus();
    } finally {
      setBusy(false);
    }
  };
  const deny = () => {
    if (busy) return;
    setBusy(true);
    void api
      .denyPairing(pairing.id)
      .catch(fail)
      .finally(() => setBusy(false));
  };
  return (
    <DialogFrame
      role="alertdialog"
      width={460}
      lead={
        <Tile tone="accent">
          <Link2 />
        </Tile>
      }
      title="Pair a browser"
      description={
        <>
          A browser extension asks to pair with the Vault <b>“{pairing.vaultName}”</b>. If this was you, name this browser so you
          can recognise it later.
        </>
      }
      onEscape={deny}
      hint={
        <>
          <Info />
          It can ask for Entries while the Vault is open.
        </>
      }
      actions={
        <>
          <Button disabled={busy} onClick={deny} shortcut="Esc">
            Deny
          </Button>
          <Button variant="primary" disabled={busy || !armed} onClick={() => void approve()} shortcut="↵">
            Pair
          </Button>
        </>
      }
    >
      <div className="field">
        <label htmlFor="pairing-name">Browser name</label>
        <div className={cn("input", error && "invalid")}>
          <Globe className="ico-sm subtle" />
          <input
            ref={field}
            id="pairing-name"
            autoFocus
            autoComplete="off"
            spellCheck={false}
            value={name}
            placeholder="e.g. Chrome on my laptop"
            aria-invalid={error !== null}
            onChange={(event) => {
              setName(event.target.value);
              setError(null);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") {
                event.preventDefault();
                void approve();
              }
            }}
          />
        </div>
        {error ? (
          <div className="error-msg">
            <CircleAlert className="ico-sm" />
            <span>{error}</span>
          </div>
        ) : (
          known.length > 0 && (
            <div className="dg-known">
              Already paired:
              {known.map((known) => (
                <span key={known.name} className="badge">
                  {known.shownName}
                </span>
              ))}
            </div>
          )
        )}
      </div>
    </DialogFrame>
  );
}

/** Allow or Deny, remembered on the Entries if the user wants. Escape denies; nothing on the
 * keyboard allows, so a keystroke meant for something else never gives a site access. The first
 * answer is the one sent: a second click or an Escape after it answers nothing. */
function AccessDialog({ access }: { access: NonNullable<WorkspaceSnapshot["pendingAccess"]> }) {
  const [remember, setRemember] = useState(false);
  const [busy, setBusy] = useState(false);
  const armed = useArmed();
  const answer = (allow: boolean) => {
    if ((allow && !armed) || busy) return;
    setBusy(true);
    void api
      .answerAccess(access.id, allow, remember)
      .then(() =>
        toast(
          <>
            {allow ? "Allowed" : "Denied"} <b>{access.site}</b>
            {remember && <span className="subtle"> · remembered</span>}
          </>,
          { icon: allow ? "check" : Shield },
        ),
      )
      .catch(fail)
      .finally(() => setBusy(false));
  };
  const count = access.entries.length;
  return (
    <DialogFrame
      role="alertdialog"
      width={500}
      autoFocus={false}
      lead={<RequestKicker pairings={access.pairings} what="Browser request" asked={access.asked} />}
      title="Allow access?"
      onEscape={() => answer(false)}
      hint={
        <>
          <Shield />
          Not signing in? Deny.
        </>
      }
      actions={
        <>
          <Button disabled={busy} onClick={() => answer(false)} shortcut="Esc">
            Deny
          </Button>
          <Button variant="primary" disabled={!armed || busy} onClick={() => answer(true)}>
            Allow
          </Button>
        </>
      }
    >
      <SiteAddress origin={access.origin} via={`asks for ${count} ${count === 1 ? "Entry" : "Entries"}`} />
      {access.formOrigin && <SiteAddress origin={access.formOrigin} via="its form sends them here" />}
      <p className="dialog-desc m-0">
        {access.formSite ? (
          <>
            <b>{access.site}</b> asks for these Entries, and its form sends them to <b>{access.formSite}</b>. Allow only if
            you are signing in there and trust both.
          </>
        ) : (
          <>
            <b>{access.site}</b> asks for these Entries. Allow only if you are signing in there.
          </>
        )}
      </p>
      <div className="dg-list">
        {access.entries.map((entry) => (
          <AskedEntryRow key={`${entry.vault}:${entry.entry}`} entry={entry} />
        ))}
      </div>
      <button type="button" className="dg-checkrow" role="checkbox" aria-checked={remember} onClick={() => setRemember(!remember)}>
        <span className={cn("check", remember && "is-on")} />
        <span>
          Remember this decision for <b>{access.site}</b>
          {access.formSite && (
            <>
              {" "}
              and <b>{access.formSite}</b>
            </>
          )}
        </span>
      </button>
    </DialogFrame>
  );
}

/** An Agent host asks whether an Agent pairing may use an Entry's secret to run a command, send it
 * in an HTTP request, or have it revealed, or whether a Gateway pairing may resolve the value of an
 * Entry marked Always ask (ADR 0016). Allow or Deny, remembered for the program or host as an
 * Agent access decision in the Vault if the user wants, except for shells and interpreters, reveals
 * and Entries marked Always ask, which ask every time. A reveal is the one use that hands the value to the Agent's model,
 * so its prompt says so, in place of a command, and its button says Reveal. A resolve names no
 * program: its prompt says that the value goes to the gateway, and for whom the gateway claims it
 * is, under a label that says it is an unverified claim ahead of it, outside the box that scrolls
 * a long claim, so the gateway's own text can't push the label out of sight. Escape denies; nothing
 * on the keyboard allows. The host denies it by itself once the countdown runs out, and the dialog
 * goes. */
function AgentPromptDialog({ prompt }: { prompt: NonNullable<WorkspaceSnapshot["pendingAgentPrompt"]> }) {
  const [remember, setRemember] = useState(false);
  const [busy, setBusy] = useState(false);
  const armed = useArmed();
  const now = useNow(1000);
  const left = secondsLeft(prompt.expires, now);
  const claim = claimParts(prompt);
  const answer = (allow: boolean) => {
    if ((allow && !armed) || busy) return;
    setBusy(true);
    const remembered = remember && prompt.canRemember;
    void api
      .answerAgentPrompt(prompt.host, prompt.id, allow, remembered)
      .then(() =>
        toast(
          <>
            {prompt.reveal ? (
              <>
                {allow ? "Revealed" : "Didn't reveal"} <b>{prompt.entryTitle}</b> to <b>{prompt.pairing}</b>
              </>
            ) : prompt.resolve ? (
              <>
                {allow ? "Allowed" : "Denied"} <b>{prompt.pairing}</b> resolving <b>{prompt.entryTitle}</b>
              </>
            ) : (
              <>
                {allow ? "Allowed" : "Denied"} <b>{prompt.pairing}</b> using <b>{prompt.entryTitle}</b>{" "}
                {prompt.httpHost ? "at" : "with"} <b>{prompt.program}</b>
              </>
            )}
            {remembered && <span className="subtle"> · remembered</span>}
          </>,
          { icon: allow ? "check" : Shield },
        ),
      )
      .catch(fail)
      .finally(() => setBusy(false));
  };
  return (
    <DialogFrame
      role="alertdialog"
      width={520}
      autoFocus={false}
      lead={
        <Kicker icon={prompt.resolve ? <Waypoints /> : <Bot />}>
          {[
            `${prompt.pairing} on ${prompt.hostName}`,
            prompt.resolve ? "Gateway request" : "Agent request",
            ...(prompt.more > 0 ? [`${prompt.more} more waiting`] : []),
          ]}
        </Kicker>
      }
      title={
        prompt.reveal
          ? `Reveal “${prompt.entryTitle}” to ${prompt.pairing}?`
          : prompt.resolve
            ? `Let ${prompt.pairing} resolve “${prompt.entryTitle}”?`
            : `Let ${prompt.pairing} use “${prompt.entryTitle}”?`
      }
      onEscape={() => answer(false)}
      hint={
        <>
          <Timer />
          Denied in {left} s
        </>
      }
      actions={
        <>
          <Button disabled={busy} onClick={() => answer(false)} shortcut="Esc">
            Deny
          </Button>
          <Button variant={prompt.reveal ? "danger" : "primary"} disabled={!armed || busy} onClick={() => answer(true)}>
            {prompt.reveal ? "Reveal" : "Allow"}
          </Button>
        </>
      }
    >
      <div className="dg-subject">
        <span className="dg-gico">
          <KeyRound />
        </span>
        <div className="min-w-0">
          <div className="t truncate">{prompt.entryTitle}</div>
          <div className="u truncate">{prompt.reference}</div>
        </div>
      </div>
      {prompt.reveal ? (
        <div className="dg-reveal" role="note">
          <Eye />
          <span>
            An Agent paired as <b>{prompt.pairing}</b> on <b>{prompt.hostName}</b> asks to see this secret. If you
            reveal it, <b>the value itself goes to the Agent and into its model's context</b>, where keefast can no
            longer hide or take it back. Reveal only a secret that must be written somewhere, and only if you expect it.
          </span>
        </div>
      ) : prompt.resolve ? (
        <>
          {claim && (
            <div className="field">
              <label id="resolve-claim">Claimed for, unverified: the gateway says so, keefast can't check it</label>
              <div className="dg-command" aria-labelledby="resolve-claim">
                <span className="prompt" aria-hidden>
                  →
                </span>
                <code>{claim}</code>
              </div>
            </div>
          )}
          <p className="dialog-desc m-0">
            A Gateway paired as <b>{prompt.pairing}</b> asks <b>{prompt.hostName}</b> for this secret's value, for one
            of its own agents. If you allow it, <b>the value goes to the gateway</b>, which promises to keep it from its
            models. Allow only if you expect it.
          </p>
        </>
      ) : prompt.httpHost ? (
        <>
          <div className="dg-command" aria-label="Request">
            <span className="prompt" aria-hidden>
              →
            </span>
            <code>{prompt.command.join(" ")}</code>
          </div>
          <p className="dialog-desc m-0">
            An Agent paired as <b>{prompt.pairing}</b> asks <b>{prompt.hostName}</b> to send this request to{" "}
            <b>{prompt.httpHost}</b>, with the secret where its placeholder is. Allow only if you expect it.
          </p>
        </>
      ) : (
        <>
          <div className="dg-command" aria-label="Command">
            <span className="prompt" aria-hidden>
              $
            </span>
            <code>{commandLine(prompt.command)}</code>
          </div>
          <p className="dialog-desc m-0">
            An Agent paired as <b>{prompt.pairing}</b> asks to run this on <b>{prompt.hostName}</b>, with the secret in
            the program's environment. Allow only if you expect it.
          </p>
        </>
      )}
      {prompt.canRemember ? (
        <button type="button" className="dg-checkrow" role="checkbox" aria-checked={remember} onClick={() => setRemember(!remember)}>
          <span className={cn("check", remember && "is-on")} />
          <span>
            Remember this decision for <b>{prompt.program}</b>
          </span>
        </button>
      ) : (
        <p className="dg-note m-0">
          <Info />
          <span>
            {prompt.reveal ? (
              "This answer is never remembered: keefast asks every time a value is revealed."
            ) : prompt.alwaysAsk ? (
              <>
                <b>{prompt.entryTitle}</b> is marked Always ask, so keefast asks every time it is used and never remembers
                your answer.
              </>
            ) : (
              <>
                <b>{prompt.program}</b> can run anything, so keefast asks every time it is used.
              </>
            )}
          </span>
        </p>
      )}
    </DialogFrame>
  );
}

/** What a change pushes out of an Entry's history, as core counts it: how many of the versions already
 * there go, oldest first, and the version it replaces when even that can't be kept, so the change
 * can't be undone from the history. */
function HistoryWarning({ title, versions, replaced }: { title: string; versions: number; replaced: boolean }) {
  if (replaced) {
    const earlier = versions === 1 ? "its 1 earlier version goes" : `its ${versions} earlier versions go`;
    return (
      <>
        <b>This change can't be undone from {title}'s history</b>: the Vault can't keep the version it replaces
        {versions > 0 ? `, and ${earlier} too` : ""}, for good once the Vault is saved.
      </>
    );
  }
  return (
    <>
      <b>{title}</b>'s history is full: keeping the version this replaces drops{" "}
      <b>{versions === 1 ? "its oldest version" : `its ${versions} oldest versions`}</b>, for good once the Vault is saved.
    </>
  );
}

/** What a write's prompt calls its action. */
function writeVerb(action: string): { verb: string; noun: string } {
  switch (action) {
    case "create":
    case "create_login":
      return { verb: "create", noun: action === "create" ? "this Entry" : "this login" };
    default:
      return { verb: "change", noun: action === "update_login" ? "this login" : "this Entry" };
  }
}

/** The most field names a write's prompt lists; the rest are counted. */
export const MAX_SHOWN_FIELDS = 8;

/** An Agent host asks whether a pairing may write: change fields of an Entry, or create one in a
 * Group, outside its own subgroup where no Standing approval covers it, to an Entry marked Always
 * ask, or a change that would push the oldest version out of the Entry's history, which it then
 * says. It names the Entry, or the Group and title of the new one, and the fields' names, each on
 * its own so that none run together, never a value, each cut to one short line since the pairing
 * wrote them, and whom a gateway says it writes for. Allow or Deny, never remembered: a write
 * names no program to remember it for. Escape denies; nothing on the keyboard allows. */
function AgentWriteDialog({ prompt }: { prompt: NonNullable<WorkspaceSnapshot["pendingAgentPrompt"]> }) {
  const [busy, setBusy] = useState(false);
  const armed = useArmed();
  const now = useNow(1000);
  const left = secondsLeft(prompt.expires, now);
  const write = prompt.write!;
  const { verb, noun } = writeVerb(write.action);
  const title = oneLine(prompt.entryTitle);
  const pairing = oneLine(prompt.pairing, 40);
  const shown = write.fields.slice(0, MAX_SHOWN_FIELDS).map((field) => oneLine(field, 40));
  const dropsHistory = write.dropsVersions > 0 || write.losesReplaced;
  const unshown = write.fields.length - shown.length;
  const gateway = write.action === "create_login" || write.action === "update_login";
  const claim = claimParts(prompt);
  const answer = (allow: boolean) => {
    if ((allow && !armed) || busy) return;
    setBusy(true);
    void api
      .answerAgentPrompt(prompt.host, prompt.id, allow, false)
      .then(() =>
        toast(
          <>
            {allow ? "Allowed" : "Denied"} <b>{pairing}</b> to {verb} <b>{title}</b>
          </>,
          { icon: allow ? "check" : Shield },
        ),
      )
      .catch(fail)
      .finally(() => setBusy(false));
  };
  return (
    <DialogFrame
      role="alertdialog"
      width={520}
      autoFocus={false}
      lead={
        <Kicker icon={<Bot />}>
          {[`${pairing} on ${prompt.hostName}`, gateway ? "Gateway write" : "Agent write", ...(prompt.more > 0 ? [`${prompt.more} more waiting`] : [])]}
        </Kicker>
      }
      title={`Let ${pairing} ${verb} “${title}”?`}
      onEscape={() => answer(false)}
      hint={
        <>
          <Timer />
          Denied in {left} s
        </>
      }
      actions={
        <>
          <Button disabled={busy} onClick={() => answer(false)} shortcut="Esc">
            Deny
          </Button>
          <Button variant="primary" disabled={!armed || busy} onClick={() => answer(true)}>
            Allow
          </Button>
        </>
      }
    >
      <div className="dg-subject">
        <span className="dg-gico">
          <PencilLine />
        </span>
        <div className="min-w-0">
          <div className="t truncate">{title}</div>
          <div className="u truncate">{oneLine(prompt.reference, 120)}</div>
        </div>
      </div>
      <p className="dialog-desc m-0">
        {gateway ? "A gateway" : "An Agent"} paired as <b>{pairing}</b> asks <b>{prompt.hostName}</b> to {verb} {noun}
        {write.newIn !== null && (
          <>
            {" "}
            in <b>{oneLine(write.newIn, 120)}</b>
          </>
        )}
        {shown.length > 0 && (
          <>
            , setting{" "}
            {shown.map((field, at) => (
              <span key={at}>
                {at > 0 && ", "}
                <code className="dg-field">{field}</code>
              </span>
            ))}
            {unshown > 0 && ` and ${unshown} more`}
          </>
        )}
        . {verb === "change" && !dropsHistory ? "keefast keeps the version it replaces in the Entry's history. " : ""}
        Allow only if you expect it.
      </p>
      {claim && (
        <div className="field">
          <label id="write-claim">Claimed for, unverified: the gateway says so, keefast can't check it</label>
          <div className="dg-command" aria-labelledby="write-claim">
            <span className="prompt" aria-hidden>
              →
            </span>
            <code>{claim}</code>
          </div>
        </div>
      )}
      {dropsHistory && (
        <p className="dg-note dg-warn m-0">
          <TriangleAlert />
          <span>
            <HistoryWarning title={title} versions={write.dropsVersions} replaced={write.losesReplaced} />
          </span>
        </p>
      )}
      <p className="dg-note m-0">
        <Info />
        <span>
          {prompt.alwaysAsk ? (
            <>
              <b>{title}</b> is marked Always ask, so keefast asks every time it is written and never remembers your answer.
            </>
          ) : dropsHistory ? (
            "keefast asks about every change that would drop a version, whatever the Standing approvals, and never remembers your answer."
          ) : (
            "keefast never remembers an answer about a write. A Standing approval on the Group lets this pairing write there without asking."
          )}
        </span>
      </p>
    </DialogFrame>
  );
}

/** An MCP client asks an Agent host to pair by OAuth: its consent page, in the user's browser,
 * shows a code, which the user types here to approve it, naming the Agent pairing and choosing the
 * subgroups it also reads. Typing the code, not just pressing Approve, is what proves the request
 * is the one in the user's own browser. A client paired already is just let in again. Enter
 * approves from anywhere in the form but a button (a checkbox row toggles), once the code is
 * whole; Escape denies; a wrong code says so and lets the user try again. */
function AgentConsentDialog({ consent }: { consent: NonNullable<WorkspaceSnapshot["pendingAgentConsent"]> }) {
  const again = consent.pairedAs !== null;
  const [code, setCode] = useState("");
  const [name, setName] = useState(() => consent.client.replaceAll("/", "-"));
  const [reads, setReads] = useState<string[]>([]);
  const [canCreate, setCanCreate] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const armed = useArmed();
  const now = useNow(1000);
  const left = secondsLeft(consent.expires, now);
  const typed = normaliseCode(code);
  const complete = typed.length === 8;
  const approve = async () => {
    if (!armed || busy || !complete) return;
    setBusy(true);
    try {
      await api.answerAgentConsent(consent.host, consent.id, true, typed, name, reads, canCreate);
      toast(
        <>
          {again ? "Let in" : "Paired"} <b>{consent.client}</b> as <b>{consent.pairedAs ?? name.trim()}</b> on{" "}
          {consent.hostName}
        </>,
        { icon: Plug },
      );
    } catch (failure) {
      setError(errorMessage(failure));
      field.current?.focus();
    } finally {
      setBusy(false);
    }
  };
  const deny = () => {
    if (busy) return;
    void api
      .answerAgentConsent(consent.host, consent.id, false, "", "", [], false)
      .then(() => toast(<>Sent <b>{consent.client}</b> away</>, { icon: Shield }))
      .catch(fail);
  };
  const toggle = (subgroup: string) =>
    setReads((current) => (current.includes(subgroup) ? current.filter((known) => known !== subgroup) : [...current, subgroup]));
  return (
    <DialogFrame
      role="alertdialog"
      width={500}
      lead={
        <Kicker icon={<Bot />}>
          {[consent.hostName, "Agent pairing by OAuth", ...(consent.more > 0 ? [`${consent.more} more waiting`] : [])]}
        </Kicker>
      }
      title={again ? `Let “${consent.client}” in again?` : `Pair “${consent.client}” as an Agent?`}
      onEscape={deny}
      onKeyDown={(event) => {
        if (event.key === "Enter" && !(event.target instanceof HTMLButtonElement)) {
          event.preventDefault();
          void approve();
        }
      }}
      hint={
        <>
          <Timer />
          Expires in {left >= 60 ? `${Math.ceil(left / 60)} min` : `${left} s`}
        </>
      }
      actions={
        <>
          <Button disabled={busy} onClick={deny} shortcut="Esc">
            Deny
          </Button>
          <Button variant="primary" disabled={!armed || busy || !complete} onClick={() => void approve()} shortcut="↵">
            {again ? "Let in" : "Approve"}
          </Button>
        </>
      }
    >
      <div className="dg-subject">
        <span className="dg-gico">
          <Plug />
        </span>
        <div className="min-w-0">
          <div className="t truncate">{consent.client}</div>
          <div className="u truncate">Returns to {consent.redirect}</div>
        </div>
      </div>
      <div className="field">
        <label htmlFor="consent-code">Code on the consent page</label>
        <div className={cn("input dg-code", error && "invalid")}>
          <input
            ref={field}
            id="consent-code"
            autoFocus
            autoComplete="off"
            autoCapitalize="characters"
            spellCheck={false}
            inputMode="text"
            value={formatCode(code)}
            placeholder="ABCD-EFGH"
            aria-invalid={error !== null}
            onChange={(event) => {
              setCode(event.target.value);
              setError(null);
            }}
          />
        </div>
        {error ? (
          <div className="error-msg">
            <CircleAlert className="ico-sm" />
            <span>{error}</span>
          </div>
        ) : (
          <p className="dg-note m-0">
            <Info />
            <span>
              Only the browser that asked shows this code. If you didn't just connect <b>{consent.client}</b>, deny.
            </span>
          </p>
        )}
      </div>
      {again ? (
        <p className="dg-note m-0">
          <Info />
          <span>
            It is paired already as <b>{consent.pairedAs}</b>, and keeps what that pairing reads.
          </span>
        </p>
      ) : (
        <>
          <div className="field">
            <label htmlFor="consent-name">Agent pairing name</label>
            <div className="input">
              <Bot className="ico-sm subtle" />
              <input
                id="consent-name"
                autoComplete="off"
                spellCheck={false}
                value={name}
                onChange={(event) => {
                  setName(event.target.value);
                  setError(null);
                }}
              />
            </div>
            <p className="dg-note m-0">
              <Folder />
              <span>
                It reads and writes its own subgroup, <b>{name.trim() || consent.client}</b>, of the Agent group.
              </span>
            </p>
          </div>
          {consent.subgroups.length > 0 && (
            <div className="field" role="group" aria-label="Also reads">
              <label>Also reads</label>
              {consent.subgroups.map((subgroup) => (
                <button
                  key={subgroup}
                  type="button"
                  className="dg-checkrow"
                  role="checkbox"
                  aria-checked={reads.includes(subgroup)}
                  onClick={() => toggle(subgroup)}
                >
                  <span className={cn("check", reads.includes(subgroup) && "is-on")} />
                  <span>{subgroup}</span>
                </button>
              ))}
            </div>
          )}
          <button
            type="button"
            className="dg-checkrow"
            role="checkbox"
            aria-checked={canCreate}
            onClick={() => setCanCreate(!canCreate)}
          >
            <span className={cn("check", canCreate && "is-on")} />
            <span>May create Entries in its own subgroup</span>
          </button>
        </>
      )}
    </DialogFrame>
  );
}

/** A tool on another machine asking an Agent host for an Agent pairing (`keefast-agent connect`):
 * the tool, name and address as what the request claims, and Connect's three questions: the Pairing
 * scope (nothing ticked: its own subgroup alone), Unattended, off, and, with it, the shells box,
 * unticked. A request this keefast didn't start takes the code `keefast-agent connect` printed,
 * typed: no Approver is ever told it, so only whoever started the request can approve it, and the
 * host checks it. Enter in the code field approves, as nothing is granted without the right code; a
 * wrong code says so under the field and lets the user try again, until too many deny the request;
 * any other failure is the dialog's. It says to deny a request the user doesn't recognise, and,
 * when more wait, that the code they have may be for another. A request this keefast's Connect
 * started has nothing to type, as the app sends its own code, and no Enter shortcut: approving it
 * takes a click. */
function AgentPairingRequestDialog({ request }: { request: NonNullable<WorkspaceSnapshot["pendingAgentPairingRequest"]> }) {
  const [code, setCode] = useState("");
  const [codeError, setCodeError] = useState<string | null>(null);
  const [name, setName] = useState(request.name);
  const [scope, setScope] = useState<GroupId[]>([]);
  const [unattended, setUnattended] = useState(false);
  const [shells, setShells] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const field = useRef<HTMLInputElement>(null);
  const armed = useArmed();
  const now = useNow(1000);
  const left = secondsLeft(request.expires, now);
  const settings = { agentGroup: request.agentGroup, groups: request.groups, hiddenGroups: request.hiddenGroups };
  const agentGroup = request.groups.find((group) => group.id === request.agentGroup);
  const ready = request.agentGroup !== null;
  // A request started here sends no code: the app sends the one it was given.
  const typed = request.startedHere ? "" : normaliseCode(code);
  const complete = request.startedHere || typed.length === 8;
  const approve = async () => {
    if (!armed || busy || !ready || !complete) return;
    setBusy(true);
    try {
      await api.answerAgentPairingRequest(request.host, request.id, true, typed, name.trim(), scope, unattended, unattended && shells);
      toast(
        <>
          Approved <b>{request.toolName}</b>: the pairing <b>{name.trim() || request.name}</b> appears on {request.hostName} once the tool has collected it
        </>,
        { icon: Plug },
      );
    } catch (failure) {
      if (failureKind(failure) === "conflict") {
        // Answered elsewhere, expired, or denied for too many wrong codes: the dialog goes.
        fail(failure);
      } else if (failureKind(failure) === "wrongCode") {
        setCodeError(errorMessage(failure));
        field.current?.focus();
      } else {
        setError(errorMessage(failure));
      }
    } finally {
      setBusy(false);
    }
  };
  const deny = () => {
    if (busy) return;
    void api
      .answerAgentPairingRequest(request.host, request.id, false, "", "", [], false, false)
      .then(() => toast(<>Denied <b>{request.toolName}</b>'s pairing request</>, { icon: Shield }))
      .catch(fail);
  };
  return (
    <DialogFrame
      role="alertdialog"
      width={500}
      lead={
        <Kicker icon={<Bot />}>
          {[
            request.hostName,
            request.startedHere ? "Started from this keefast" : "Not started from this keefast",
            ...(request.more > 0 ? [`${request.more} more waiting`] : []),
          ]}
        </Kicker>
      }
      title={`Pair “${request.toolName}” as an Agent?`}
      onEscape={deny}
      hint={
        <>
          <Timer />
          Expires in {countdown(left)}
        </>
      }
      actions={
        <>
          <Button disabled={busy} onClick={deny} shortcut="Esc">
            Deny
          </Button>
          {/* Enter approves only from the code field: a request started here takes a click. */}
          <Button variant="primary" disabled={!armed || busy || !ready || !complete} onClick={() => void approve()}>
            Approve
          </Button>
        </>
      }
    >
      {request.startedHere ? (
        <>
          <div className="dg-subject">
            <span className="dg-gico">
              <Plug />
            </span>
            <div className="min-w-0">
              <div className="t truncate">{request.toolName}</div>
              <div className="u truncate">On this computer, which you are connecting from Settings</div>
            </div>
          </div>
          <p className="dg-note m-0">
            <Info />
            <span>This keefast asked for it, so it sends the request's code itself: there is nothing to type.</span>
          </p>
        </>
      ) : (
        <>
          <div className="dg-reveal" role="note">
            <TriangleAlert />
            <span>
              This keefast didn't ask for it: anyone who can reach {request.hostName} can ask. Type the code <code>keefast-agent connect</code> printed
              on the machine you are connecting. Don't recognise it? Deny it: denying needs no code.
              {request.more > 0 &&
                ` ${request.more} more ${request.more === 1 ? "request waits: the code you have may be for it." : "requests wait: the code you have may be for one of them."}`}
            </span>
          </div>
          <div className="field">
            <label htmlFor="pairing-request-code">Code keefast-agent connect printed</label>
            <div className={cn("input dg-code", codeError && "invalid")}>
              <input
                ref={field}
                id="pairing-request-code"
                autoFocus
                autoComplete="off"
                autoCapitalize="characters"
                spellCheck={false}
                inputMode="text"
                value={formatCode(code)}
                placeholder="ABCD-EFGH"
                aria-invalid={codeError !== null}
                onChange={(event) => {
                  setCode(event.target.value);
                  setCodeError(null);
                }}
                onKeyDown={(event) => {
                  if (event.key === "Enter") {
                    event.preventDefault();
                    void approve();
                  }
                }}
              />
            </div>
            {codeError !== null && (
              <div className="error-msg">
                <CircleAlert className="ico-sm" />
                <span>
                  {codeError}
                  {request.more > 0 &&
                    ` It may be the code of ${request.more === 1 ? "the other request" : `one of the ${request.more} other requests`} waiting: if this one isn't yours, deny it.`}
                </span>
              </div>
            )}
          </div>
          <p className="dg-note m-0">
            <Info />
            <span>
              Says it is {request.toolName}
              {request.source !== null && <>, from {request.source}</>}. The tool, the name and the address are what the request says, unchecked.
            </span>
          </p>
        </>
      )}
      {!ready && (
        <div className="error-msg" role="alert">
          <CircleAlert className="ico-sm" />
          <span>{request.hostName}'s Vault has no Agent group: choose one in its settings first.</span>
        </div>
      )}
      <div className="field">
        <label htmlFor="pairing-request-name">Agent pairing name</label>
        <div className="input">
          <Bot className="ico-sm subtle" />
          <input
            id="pairing-request-name"
            autoComplete="off"
            spellCheck={false}
            value={name}
            onChange={(event) => {
              setName(event.target.value);
              setError(null);
            }}
          />
        </div>
      </div>
      {ready && (
        <div className="field" role="group" aria-label="Pairing scope">
          <label>Pairing scope</label>
          <p className="dg-note m-0">
            <Folder />
            <span>
              Nothing ticked: only its own subgroup, <b>{name.trim() || request.name}</b>, of {agentGroup?.name ?? "the Agent group"}. It can't create Entries.
            </span>
          </p>
          <ScopePicker settings={settings} own={null} scope={scope} onChange={setScope} />
        </div>
      )}
      <Check checked={unattended} onCheckedChange={setUnattended}>
        Unattended
      </Check>
      {unattended && (
        <>
          <p className="dg-note m-0">
            <Info />
            <span>
              {unattendedCoversText(
                ready ? settings : { agentGroup: null, groups: [], hiddenGroups: [] },
                scope,
                shells
                  ? " Shells and interpreters too."
                  : ` Shells and interpreters are left to the Default agent policy of ${request.hostName}'s Vault, which asks or denies: tick “Also shells and interpreters” to let them through.`,
              )}
            </span>
          </p>
          <Check checked={shells} onCheckedChange={setShells}>
            Also shells and interpreters
          </Check>
        </>
      )}
      {error !== null && (
        <div className="error-msg" role="alert">
          <CircleAlert className="ico-sm" />
          <span>{error}</span>
        </div>
      )}
    </DialogFrame>
  );
}

/** The backend's kind of `failure`, such as "conflict" (what was answered is gone) or "wrongCode". */
function failureKind(failure: unknown): unknown {
  return typeof failure === "object" && failure !== null && "kind" in failure ? failure.kind : null;
}

/** A site's full address, its scheme muted: "https://github.com". Plain `http` gets an open lock. */
function SiteAddress({ origin, via }: { origin: string; via: string }) {
  const { scheme, rest } = splitOrigin(origin);
  const secure = scheme === "https://";
  return (
    <div className="dg-addr">
      <span className={cn("lockico", !secure && "insecure")} title={secure ? undefined : "Not encrypted"}>
        {secure ? <Lock /> : <LockOpen />}
      </span>
      <span className="host">
        <span className="scheme">{scheme}</span>
        {rest}
      </span>
      <span className="via">{via}</span>
    </div>
  );
}

function AskedEntryRow({ entry }: { entry: AskedEntry }) {
  const detail = useEntry(entry.vault, entry.entry).data;
  return (
    <div className="li">
      {detail ? <EntryAvatar entry={detail} size={28} /> : <span className="dg-gico" />}
      <div className="min-w-0">
        <div className="t truncate">{entry.title}</div>
        <div className="u truncate">{entry.username}</div>
      </div>
      <span className="badge">{entry.vaultName}</span>
    </div>
  );
}

/** Where a captured login goes: an Entry to update, or a Group for a new Entry, the suggested
 * place chosen (the Browser group, or the Entry the extension picked), and its username, and a
 * new Entry's title, which the user may change first. ↑ ↓ choose, Enter saves, Escape cancels.
 * The captured password is never shown. */
function LoginDialog({ login }: { login: NonNullable<WorkspaceSnapshot["pendingLogin"]> }) {
  const [chosen, setChosen] = useState<LoginTarget>(login.suggested);
  const [title, setTitle] = useState(login.site);
  const [username, setUsername] = useState(login.username);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    list.current?.querySelector(".is-on")?.scrollIntoView({ block: "nearest" });
  }, [chosen]);
  const save = async () => {
    if (busy) return;
    setBusy(true);
    try {
      await api.saveLogin(login.id, chosen, {
        // An Entry updated keeps its own title.
        title: chosen.kind === "newEntry" ? title : null,
        username,
      });
      toast(
        <>
          Saved the login for <b>{login.site}</b>
        </>,
      );
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  };
  const cancel = () => void api.cancelLogin(login.id).catch(fail);
  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    // In a text field, the arrows move the caret.
    const typing = event.target instanceof HTMLInputElement;
    if (!typing && (event.key === "ArrowDown" || event.key === "ArrowUp")) {
      event.preventDefault();
      setChosen(stepTarget(login.options, chosen, event.key === "ArrowDown" ? 1 : -1));
      setError(null);
    } else if (event.key === "Enter" && !(event.target instanceof HTMLButtonElement)) {
      event.preventDefault();
      void save();
    }
  };
  return (
    <DialogFrame
      width={520}
      autoFocus={false}
      lead={<RequestKicker pairings={login.pairings} what="Captured sign-in" asked={login.asked} />}
      title="Save this sign-in?"
      description={
        login.username ? (
          <>
            You signed in to <b>{login.site}</b> as <b>“{login.username}”</b>. Choose where keefast saves it.
          </>
        ) : (
          <>
            You signed in to <b>{login.site}</b>. Choose where keefast saves it.
          </>
        )
      }
      onEscape={cancel}
      onKeyDown={onKeyDown}
      hint={
        <>
          <span className="kbds">
            <kbd>↑</kbd>
            <kbd>↓</kbd>
          </span>
          to choose
        </>
      }
      actions={
        <>
          <Button onClick={cancel} shortcut="Esc">
            Cancel
          </Button>
          <Button variant="primary" disabled={busy} onClick={() => void save()} shortcut="↵">
            Save
          </Button>
        </>
      }
    >
      {chosen.kind === "newEntry" && (
        <div className="field">
          <label htmlFor="login-title">Title</label>
          <div className="input">
            <input
              id="login-title"
              autoComplete="off"
              spellCheck={false}
              value={title}
              placeholder={login.site}
              onChange={(event) => {
                setTitle(event.target.value);
                setError(null);
              }}
            />
          </div>
        </div>
      )}
      <div className="field">
        <label htmlFor="login-username">Username</label>
        <div className="input">
          <input
            id="login-username"
            autoComplete="off"
            spellCheck={false}
            value={username}
            onChange={(event) => {
              setUsername(event.target.value);
              setError(null);
            }}
          />
        </div>
      </div>
      <div ref={list} role="radiogroup" aria-label="Where to save the sign-in" className={cn("tl", login.options.length > 9 && "scroll")}>
        {login.options.map((option, index) =>
          option.target ? (
            <TargetRow
              key={index}
              option={option}
              target={option.target}
              on={sameTarget(option.target, chosen)}
              onChoose={() => {
                setChosen(option.target!);
                setError(null);
              }}
            />
          ) : (
            <div key={index} className="tl-head">
              {option.label}
            </div>
          ),
        )}
      </div>
      {error && (
        <div className="error-msg">
          <CircleAlert className="ico-sm" />
          <span>{error}</span>
        </div>
      )}
    </DialogFrame>
  );
}

function TargetRow({ option, target, on, onChoose }: { option: LoginOption; target: LoginTarget; on: boolean; onChoose: () => void }) {
  const common = {
    role: "radio",
    "aria-checked": on,
    onClick: onChoose,
  } as const;
  if (target.kind === "update") {
    return (
      <div className={cn("tl-row tall", on && "is-on")} {...common}>
        <span className={cn("radio", on && "is-on")} />
        <UpdateLabel target={target} fallback={option.label} />
        {option.detail && <span className="badge">{option.detail}</span>}
      </div>
    );
  }
  const { name, isNew } = splitNewGroup(option.label);
  const icon = isNew ? <FolderPlus /> : option.icon ? <GroupIcon icon={option.icon} /> : <Folder />;
  return (
    <div className={cn("tl-row", on && "is-on")} style={{ paddingLeft: 8 + Math.max(0, option.depth - 1) * 20 }} {...common}>
      <span className={cn("radio", on && "is-on")} />
      {option.depth <= 1 ? <VaultGlyph vault={target.vault} /> : icon}
      <span className={cn("lbl truncate", option.depth <= 1 && "font-medium")}>
        {name}
        {isNew && <span className="subtle"> (new Group)</span>}
      </span>
      {option.detail && <span className="badge accent">{option.detail}</span>}
    </div>
  );
}

function VaultGlyph({ vault }: { vault: number }) {
  const summary = useWorkspace().data?.vaults.find((summary) => summary.id === vault);
  const Icon = summary ? vaultIcon(summary) : Lock;
  return <Icon />;
}

function UpdateLabel({ target, fallback }: { target: Extract<LoginTarget, { kind: "update" }>; fallback: string }) {
  const entry = useEntry(target.vault, target.entry).data;
  if (!entry) return <span className="lbl truncate">{fallback}</span>;
  return (
    <>
      <EntryAvatar entry={entry} size={26} />
      <div className="lbl truncate">
        <div className="t truncate">{entry.title}</div>
        <div className="u truncate">{entry.username}</div>
      </div>
    </>
  );
}
