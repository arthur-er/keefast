// The popup: says whether keefast can fill sign-in forms, pairs the browser, lists the page's
// Entries to fill, with their TOTP codes on a 2FA step and the site's Main Entry first, pinned
// and unpinned there, and fills new passwords from keefast's generator. Its settings turn
// keefast's icons in sign-in fields on and off, and say what a pick in the palette remembers.
// It never asks for a master password: keefast is unlocked in keefast itself (ADR 0001), which
// Open keefast brings to the front. It follows keefast locking and unlocking while open, and its
// Lock Vaults locks keefast.
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { browser, type Browser } from "wxt/browser";
import { Lock, Pin, PinOff, RefreshCw } from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Separator } from "@/components/ui/separator";
import { Switch } from "@/components/ui/switch";
import type { EntrySummary } from "@/companion";
import { explain } from "@/explain";
import { type PageFields, isTwoFactorStep } from "@/forms";
import type { FailureReason, Status } from "@/keefast";
import type { Answer, Answers, PopupMessage, Request } from "@/messages";
import {
  ALL_SITES,
  addSiteOnPick,
  autoSetMainOnPick,
  fieldIconsOnFocus,
  hiddenSites,
} from "@/settings";

async function ask<R extends Request>(request: R): Promise<Answer<Answers[R["type"]]>> {
  return browser.runtime.sendMessage(request);
}

type View =
  | {
      kind: "message";
      title: string;
      detail?: string;
      retry?: boolean;
      /** Offers Open keefast: keefast runs, locked. */
      openApp?: boolean;
    }
  | { kind: "pair" }
  | {
      kind: "entries";
      tab: number;
      entries: EntrySummary[];
      fields: PageFields;
      mainEntry?: string;
    };

function failure(reason: FailureReason, retry = false): View {
  const [title, detail] = explain(reason);
  return { kind: "message", title, detail, retry, openApp: reason === "locked" };
}

async function activeTab(): Promise<Browser.tabs.Tab | undefined> {
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  return tab;
}

export function Popup() {
  const [view, setView] = useState<View>({ kind: "message", title: "Connecting to keefast…" });
  // With several Vaults open, the one keefast shows may not be paired yet, beside those that are.
  const [unpairedVault, setUnpairedVault] = useState(false);
  // keefast's status as the popup last found it; Lock Vaults is offered once it is paired.
  const [status, setStatus] = useState<Status>();
  const shownStatus = useRef<Status>(undefined);

  const listEntries = useCallback(async () => {
    const tab = (await activeTab())?.id;
    if (tab === undefined)
      return setView({ kind: "message", title: "keefast can't fill this page." });
    setView({
      kind: "message",
      title: "Asking keefast for this site's Entries…",
      detail: "If keefast asks, allow this site there.",
    });
    const answer = await ask({ type: "entries", tab });
    if (!answer.ok) return setView(failure(answer.reason));
    if (answer.value === null) {
      return setView({ kind: "message", title: "keefast can't fill this page." });
    }
    setView({ kind: "entries", tab, ...answer.value });
  }, []);

  const start = useCallback(async () => {
    setView({ kind: "message", title: "Connecting to keefast…" });
    const status = await ask({ type: "status" });
    shownStatus.current = status.ok ? status.value.status : undefined;
    setStatus(shownStatus.current);
    if (!status.ok) return setView(failure(status.reason, true));
    setUnpairedVault(status.value.status === "paired" && status.value.unpairedVault);
    switch (status.value.status) {
      case "not-running":
      case "locked":
        return setView(failure(status.value.status, true));
      case "unpaired":
        return setView({ kind: "pair" });
      case "paired":
        return listEntries();
    }
  }, [listEntries]);

  useEffect(() => void start(), [start]);

  // keefast locked, unlocked, started or went while the popup is open: start again from its
  // status, so a locked popup lists the page's Entries as soon as keefast unlocks.
  useEffect(() => {
    const onMessage = (message: PopupMessage) => {
      if (message?.type !== "status-changed") return;
      if (message.status !== shownStatus.current) void start();
    };
    browser.runtime.onMessage.addListener(onMessage);
    return () => browser.runtime.onMessage.removeListener(onMessage);
  }, [start]);

  const openApp = async () => {
    const opened = await ask({ type: "open-app" });
    if (!opened.ok) setView(failure(opened.reason, true));
  };

  const lockVaults = async () => {
    setView({
      kind: "message",
      title: "Locking keefast…",
      detail: "If keefast asks about unsaved changes, answer there.",
      retry: true,
    });
    const locked = await ask({ type: "lock" });
    if (!locked.ok) setView(failure(locked.reason, true));
  };

  const pair = async () => {
    setUnpairedVault(false);
    setView({
      kind: "message",
      title: "Approve the Pairing in keefast.",
      detail: "keefast asks you to name this browser.",
    });
    const paired = await ask({ type: "pair" });
    if (!paired.ok) return setView(failure(paired.reason, true));
    // Another Vault may still be unpaired.
    await start();
  };

  return (
    <div className="w-[340px] text-sm">
      <header className="flex items-center gap-2 border-b px-3 py-2.5 font-semibold">
        <img src="/icons/icon-32.png" alt="" width={20} height={20} />
        keefast
        {status === "paired" && (
          <Button
            size="sm"
            variant="ghost"
            className="ml-auto"
            title="Lock every Vault in keefast"
            onClick={() => void lockVaults()}
          >
            <Lock />
            Lock Vaults
          </Button>
        )}
      </header>
      <main className="space-y-3 p-3" aria-live="polite">
        {view.kind === "message" && (
          <>
            <Message title={view.title} detail={view.detail} />
            {(view.openApp || view.retry) && (
              <div className="flex gap-2">
                {view.openApp && <Button onClick={() => void openApp()}>Open keefast</Button>}
                {view.retry && (
                  <Button
                    variant={view.openApp ? "secondary" : "default"}
                    onClick={() => void start()}
                  >
                    Try again
                  </Button>
                )}
              </div>
            )}
          </>
        )}
        {view.kind === "pair" && (
          <>
            <Message
              title="Pair this browser with keefast."
              detail="You approve the Pairing in keefast, which then fills sign-in forms when you ask."
            />
            <Button onClick={() => void pair()}>Pair</Button>
          </>
        )}
        {view.kind === "entries" && (
          <EntryList
            tab={view.tab}
            entries={view.entries}
            fields={view.fields}
            mainEntry={view.mainEntry}
            onFailed={(failed) => setView(failed)}
          />
        )}
        {unpairedVault && view.kind !== "pair" && (
          <section className="space-y-2 border-t pt-3">
            <Message
              title="keefast shows a Vault this browser isn't paired with."
              detail="Pair it to fill from it too. The Vaults already paired keep filling."
            />
            <Button variant="secondary" onClick={() => void pair()}>
              Pair
            </Button>
          </section>
        )}
      </main>
      <Separator />
      <Settings />
    </div>
  );
}

function Message({ title, detail }: { title: string; detail?: string }) {
  return (
    <div className="space-y-0.5">
      <p className="font-medium">{title}</p>
      {detail && <p className="text-muted-foreground">{detail}</p>}
    </div>
  );
}

function EntryList({
  tab,
  entries,
  fields,
  mainEntry,
  onFailed,
}: {
  tab: number;
  entries: EntrySummary[];
  fields: PageFields;
  mainEntry?: string;
  onFailed: (view: View) => void;
}) {
  const twoFactor = isTwoFactorStep(fields);
  const [mainUuid, setMainUuid] = useState(mainEntry);

  useEffect(() => setMainUuid(mainEntry), [mainEntry]);

  const ordered = useMemo(() => {
    if (!mainUuid) return entries;
    const index = entries.findIndex((entry) => entry.uuid === mainUuid);
    if (index <= 0) return entries;
    return [entries[index]!, ...entries.slice(0, index), ...entries.slice(index + 1)];
  }, [entries, mainUuid]);

  const toggleMain = async (uuid: string) => {
    const next = mainUuid === uuid ? null : uuid;
    const answer = await ask({ type: "set-main", tab, uuid: next });
    if (answer.ok) setMainUuid(next ?? undefined);
  };

  const fill = async (entry: EntrySummary) => {
    const filled = await ask({ type: "fill", tab, uuid: entry.uuid });
    if (filled.ok && filled.value) return window.close();
    if (!filled.ok) return onFailed(failure(filled.reason));
    const why = fields.login
      ? "This page has no sign-in form, or it changed."
      : "This page changed, or keefast no longer gives this Entry's code here.";
    onFailed({
      kind: "message",
      title: "Nothing was filled.",
      detail: `${why} Open the popup again.`,
    });
  };

  return (
    <>
      {ordered.length === 0 ? (
        twoFactor ? (
          <Message
            title="No Entry for this site has TOTP."
            detail="Set up TOTP on its Entry in keefast."
          />
        ) : (
          <Message
            title="No Entries for this site."
            detail="Sign in or sign up, and keefast offers to save it."
          />
        )
      ) : (
        <ul className="-mx-1 space-y-0.5">
          {ordered.map((entry, index) => {
            const isMain = entry.uuid === mainUuid;
            const label = entry.name || entry.username;
            return (
              <li key={entry.uuid} className="flex items-center gap-1">
                <button
                  type="button"
                  // A sign-up has more use for the generator.
                  autoFocus={index === 0 && !fields.newPassword}
                  onClick={() => void fill(entry)}
                  title={
                    entry.hasTotp && fields.totp
                      ? fields.login
                        ? "Fills its username, password and TOTP code"
                        : "Fills its TOTP code"
                      : undefined
                  }
                  className="flex min-w-0 flex-1 flex-col items-start rounded-md px-2 py-1.5 text-left outline-none hover:bg-accent focus-visible:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50"
                >
                  <span className="flex max-w-full items-center gap-2 font-medium">
                    <span className="truncate">{label}</span>
                    {isMain && (
                      <Badge variant="secondary" className="px-1.5 py-0 text-[10px]">
                        Main
                      </Badge>
                    )}
                    {entry.hasTotp && fields.totp && (
                      <Badge variant="secondary" className="px-1.5 py-0 text-[10px]">
                        TOTP
                      </Badge>
                    )}
                  </span>
                  {entry.username && (
                    <span className="max-w-full truncate text-muted-foreground">
                      {entry.username}
                    </span>
                  )}
                </button>
                <Button
                  type="button"
                  variant="ghost"
                  size="icon-xs"
                  aria-pressed={isMain}
                  aria-label={isMain ? `Unpin ${label} as Main Entry` : `Pin ${label} as Main Entry`}
                  title={isMain ? "Unpin Main Entry" : "Pin as Main Entry"}
                  className={
                    isMain
                      ? "shrink-0 text-foreground"
                      : "shrink-0 text-muted-foreground opacity-60 hover:opacity-100 focus-visible:opacity-100"
                  }
                  onClick={() => void toggleMain(entry.uuid)}
                >
                  {isMain ? <PinOff /> : <Pin />}
                </Button>
              </li>
            );
          })}
        </ul>
      )}
      {/* A 2FA step has no use for a new password; a sign-up has no use for much else. */}
      {!twoFactor && <Generator tab={tab} fields={fields} />}
    </>
  );
}

/**
 * The generator: makes a password with keefast's generator settings, shows it, and fills it
 * into the page's new password fields, when the page has them.
 */
function Generator({ tab, fields }: { tab: number; fields: PageFields }) {
  const [password, setPassword] = useState<string>();
  const [notice, setNotice] = useState<{ title: string; detail?: string }>();

  const generate = async () => {
    setNotice(undefined);
    const generated = await ask({ type: "generate", tab });
    if (generated.ok && generated.value !== null) return setPassword(generated.value);
    setPassword(undefined);
    if (!generated.ok && generated.reason === "denied") {
      setNotice({
        title: "keefast's generator settings can't make a password.",
        detail: "Change them in keefast.",
      });
    } else if (!generated.ok) {
      const [title, detail] = explain(generated.reason);
      setNotice({ title, detail });
    } else {
      setNotice({ title: "keefast can't fill this page." });
    }
  };

  const fill = async () => {
    const filled = await ask({ type: "fill-generated", tab });
    if (filled.ok && filled.value) return window.close();
    setPassword(undefined);
    setNotice({
      title: "Nothing was filled.",
      detail: "This page has no new password field, or it changed. Open the popup again.",
    });
  };

  return (
    <section className="space-y-2 border-t pt-3">
      {password === undefined ? (
        <Button
          autoFocus={fields.newPassword}
          variant={fields.newPassword ? "default" : "secondary"}
          onClick={() => void generate()}
        >
          Generate password
        </Button>
      ) : (
        <>
          <Input
            readOnly
            value={password}
            aria-label="Generated password"
            spellCheck={false}
            className="font-mono"
          />
          <div className="flex gap-2">
            {fields.newPassword && (
              <Button autoFocus onClick={() => void fill()}>
                Fill
              </Button>
            )}
            <Button variant="secondary" onClick={() => void generate()}>
              <RefreshCw />
              Another
            </Button>
          </div>
          {!fields.newPassword && (
            <p className="text-muted-foreground">This page has no new password field to fill.</p>
          )}
        </>
      )}
      {notice && <Message {...notice} />}
    </section>
  );
}

/** The extension's settings, kept on this browser only. */
function Settings() {
  const [fieldIcons, setFieldIcons] = useState(false);
  const [onlyOnFocus, setOnlyOnFocus] = useState(false);
  const [addSite, setAddSite] = useState(true);
  const [autoSetMain, setAutoSetMain] = useState(true);
  const [hidden, setHidden] = useState<{ tab: number; host: string }>();

  useEffect(() => {
    void (async () => {
      setFieldIcons(await browser.permissions.contains(ALL_SITES));
      setOnlyOnFocus(await fieldIconsOnFocus.getValue());
      setAddSite(await addSiteOnPick.getValue());
      setAutoSetMain(await autoSetMainOnPick.getValue());
      const tab = await activeTab();
      if (tab?.id === undefined || !tab.url) return;
      const url = new URL(tab.url);
      if ((await hiddenSites.getValue()).includes(url.origin)) {
        setHidden({ tab: tab.id, host: url.host });
      }
    })();
  }, []);

  const toggleFieldIcons = async (on: boolean) => {
    if (on) {
      // Asked of the user here, while the popup has their click. Injection into open tabs runs
      // from permissions.onAdded in the service worker, since Chromium's permission prompt can
      // close the popup before this resolves.
      const granted = await browser.permissions.request(ALL_SITES);
      setFieldIcons(granted);
    } else {
      // Revoking <all_urls> triggers permissions.onRemoved in the service worker, which
      // unregisters the script and sends hide-fields to open tabs and their frames.
      await browser.permissions.remove(ALL_SITES);
      setFieldIcons(false);
    }
  };

  const showAgain = async () => {
    if (!hidden) return;
    await ask({ type: "show-on-site", tab: hidden.tab });
    setHidden(undefined);
  };

  return (
    <section className="space-y-3 p-3">
      <Setting
        id="field-icons"
        label="Show keefast in sign-in fields"
        detail="Lets keefast see every page you open, to find their sign-in fields."
        checked={fieldIcons}
        onChange={(on) => void toggleFieldIcons(on)}
      />
      {fieldIcons && hidden && (
        <div className="flex items-center justify-between gap-2 text-muted-foreground">
          <span className="truncate">Hidden on {hidden.host}</span>
          <Button size="sm" variant="secondary" onClick={() => void showAgain()}>
            Show again
          </Button>
        </div>
      )}
      <Setting
        id="icons-on-focus"
        label="Show the icon only in the field I'm in"
        detail="Keeps keefast's icon off the site's own icons. Pages opened from now on follow it."
        checked={onlyOnFocus}
        onChange={(on) => {
          setOnlyOnFocus(on);
          void fieldIconsOnFocus.setValue(on);
        }}
      />
      <Setting
        id="add-site"
        label="Add the site to Entries I fill from search"
        detail="keefast then offers the Entry on the site from the start."
        checked={addSite}
        onChange={(on) => {
          setAddSite(on);
          void addSiteOnPick.setValue(on);
        }}
      />
      <Setting
        id="auto-set-main"
        label="Remember first-picked Entry as site default"
        detail="On a site with several Entries, the first you pick becomes its Main Entry, filled without asking."
        checked={autoSetMain}
        onChange={(on) => {
          setAutoSetMain(on);
          void autoSetMainOnPick.setValue(on);
        }}
      />
    </section>
  );
}

function Setting({
  id,
  label,
  detail,
  checked,
  onChange,
}: {
  id: string;
  label: string;
  detail: string;
  checked: boolean;
  onChange: (checked: boolean) => void;
}) {
  return (
    <div className="flex items-start justify-between gap-3">
      <div className="space-y-0.5">
        <Label htmlFor={id}>{label}</Label>
        <p className="text-xs text-muted-foreground">{detail}</p>
      </div>
      <Switch id={id} checked={checked} onCheckedChange={onChange} />
    </div>
  );
}
