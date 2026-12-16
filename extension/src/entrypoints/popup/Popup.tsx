// The popup: says whether keefast can fill sign-in forms, pairs the browser, lists the page's
// Entries to fill, with their TOTP codes on a 2FA step and the site's Main Entry first, pinned
// and unpinned there, and has keefast copy an Entry's username, password or TOTP code. It
// searches the paired Vaults on any tab, a new tab page or a PDF among them, and never shows or
// receives a password doing so (ADR 0007). On a payment form, it lists the Entries with a Card
// for the user to pick one to fill, showing none of its values (ADR 0010). It makes new passwords
// with keefast's generator on any tab, fills them into a page's new password fields and has
// keefast copy them, so keefast clears them from the clipboard after its wait (ADR 0004). Its
// settings turn keefast's icons in sign-in fields on and off, show again the sites they were
// hidden on, say what a pick in the palette remembers, and whether filling a login copies its
// TOTP code. It never asks for a master password: keefast is unlocked in keefast itself
// (ADR 0001), which Open keefast brings to the front. It follows keefast locking and unlocking
// while open, and its Lock Vaults locks keefast.
import {
  type KeyboardEvent,
  type ReactNode,
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { browser, type Browser } from "wxt/browser";
import {
  Clock,
  Copy,
  CreditCard,
  KeyRound,
  Lock,
  Pin,
  PinOff,
  RefreshCw,
  Search,
  User,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import { Input } from "@/components/ui/input";
import { Label } from "@/components/ui/label";
import { Separator } from "@/components/ui/separator";
import { Switch } from "@/components/ui/switch";
import type { EntrySummary, PageEntries } from "@/companion";
import { explain } from "@/explain";
import { type PageFields, isTwoFactorStep } from "@/forms";
import type { CopyableField, FailureReason, FoundEntry, Status } from "@/keefast";
import type { Answer, Answers, PopupMessage, Request } from "@/messages";
import {
  ALL_SITES,
  addSiteOnPick,
  autoSetMainOnPick,
  copyTotpOnFill,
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
      /** The site's Entries and fields; none on a tab the extension can't fill. */
      page?: PageEntries;
    };

type Notice = { title: string; detail?: string };

function failure(reason: FailureReason, retry = false): View {
  const [title, detail] = explain(reason);
  return { kind: "message", title, detail, retry, openApp: reason === "locked" };
}

function notice(reason: FailureReason): Notice {
  const [title, detail] = explain(reason);
  return { title, detail };
}

async function activeTab(): Promise<Browser.tabs.Tab | undefined> {
  const [tab] = await browser.tabs.query({ active: true, currentWindow: true });
  return tab;
}

/** How long the user may pause typing before the Vaults are searched. */
const SEARCH_DELAY_MS = 150;

const FIELD_NAMES: Record<CopyableField, string> = {
  username: "username",
  password: "password",
  totp: "TOTP code",
};

/** What the popup says once keefast copied, or didn't. */
function copiedNotice(field: CopyableField, copied: boolean): Notice {
  return copied
    ? {
        title: `keefast copied the ${FIELD_NAMES[field]}.`,
        detail:
          field === "username" ? undefined : "keefast clears it from the clipboard after its wait.",
      }
    : {
        title: "Nothing was copied.",
        detail: "That field is empty, or keefast no longer gives this Entry here.",
      };
}

export function Popup() {
  const [view, setView] = useState<View>({ kind: "message", title: "Connecting to keefast…" });
  // With several Vaults open, the one keefast shows may not be paired yet, beside those that are.
  const [unpairedVault, setUnpairedVault] = useState(false);
  // keefast's status as the popup last found it; Lock Vaults is offered once it is paired.
  const [status, setStatus] = useState<Status>();
  const shownStatus = useRef<Status>(undefined);

  const listEntries = useCallback(async (refresh = false) => {
    const tab = (await activeTab())?.id;
    if (tab === undefined)
      return setView({ kind: "message", title: "keefast can't fill this page." });
    setView({
      kind: "message",
      title: "Asking keefast for this site's Entries…",
      detail: "If keefast asks, allow this site there.",
    });
    const answer = await ask({ type: "entries", tab, ...(refresh ? { refresh } : {}) });
    if (!answer.ok) return setView(failure(answer.reason));
    setView({ kind: "entries", tab, page: answer.value ?? undefined });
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
          <div className="ml-auto flex items-center gap-1">
            {view.kind === "entries" && view.page && (
              <Button
                size="icon-sm"
                variant="ghost"
                aria-label="Refresh"
                title="Ask keefast for this site's Entries again"
                onClick={() => void listEntries(true)}
              >
                <RefreshCw />
              </Button>
            )}
            <Button
              size="sm"
              variant="ghost"
              title="Lock every Vault in keefast"
              onClick={() => void lockVaults()}
            >
              <Lock />
              Lock Vaults
            </Button>
          </div>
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
          <Ready tab={view.tab} page={view.page} onFailed={(failed) => setView(failed)} />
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

function Message({ title, detail }: Notice) {
  return (
    <div className="space-y-0.5">
      <p className="font-medium">{title}</p>
      {detail && <p className="text-muted-foreground">{detail}</p>}
    </div>
  );
}

/** Moves the focus between the rows with `↑` and `↓`, and from the search box into them. */
function moveFocus(event: KeyboardEvent<HTMLElement>) {
  if (event.key !== "ArrowDown" && event.key !== "ArrowUp") return;
  const rows = Array.from(event.currentTarget.querySelectorAll<HTMLElement>("[data-row]"));
  const search = event.currentTarget.querySelector<HTMLElement>("[data-search]");
  const index = rows.indexOf(document.activeElement as HTMLElement);
  const down = event.key === "ArrowDown";
  let next: HTMLElement | null | undefined;
  if (index === -1) {
    if (document.activeElement !== search) return;
    next = down ? rows[0] : undefined;
  } else {
    next = down ? rows[index + 1] : index === 0 ? search : rows[index - 1];
  }
  if (!next) return;
  event.preventDefault();
  next.focus();
}

/**
 * keefast paired and unlocked: the search box, the site's Entries or what the search found, the
 * Cards on a payment form, and the generator, on any tab.
 */
function Ready({
  tab,
  page,
  onFailed,
}: {
  tab: number;
  page?: PageEntries;
  onFailed: (view: View) => void;
}) {
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState<Notice>();
  const searching = query.trim() !== "";
  const twoFactor = page !== undefined && isTwoFactorStep(page.fields);

  return (
    <div className="space-y-3" onKeyDown={moveFocus}>
      <div className="relative">
        <Search className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-muted-foreground" />
        <Input
          data-search
          type="search"
          value={query}
          onChange={(event) => setQuery(event.currentTarget.value)}
          placeholder="Search keefast…"
          aria-label="Search keefast"
          // Without the site's Entries to pick from, searching is what's left to do.
          autoFocus={!page || page.entries.length === 0}
          className="pl-8"
        />
      </div>
      {status && (
        <div role="status">
          <Message {...status} />
        </div>
      )}
      {searching ? (
        <Found tab={tab} query={query} fields={page?.fields} onStatus={setStatus} />
      ) : page ? (
        <>
          <EntryList
            tab={tab}
            entries={page.entries}
            fields={page.fields}
            mainEntry={page.mainEntry}
            onFailed={onFailed}
            onStatus={setStatus}
          />
          {page.fields.payment && <Cards tab={tab} />}
        </>
      ) : (
        <Message
          title="keefast can't fill this page."
          detail="Search keefast to copy from an Entry, or make a password to copy."
        />
      )}
      {/* A 2FA step has no use for a new password. */}
      {!twoFactor && <Generator tab={tab} fields={page?.fields} />}
    </div>
  );
}

/** The buttons that have keefast copy an Entry's username, password and TOTP code. */
function CopyButtons({
  label,
  hasTotp,
  username,
  onCopy,
}: {
  label: string;
  hasTotp: boolean;
  username: string;
  onCopy: (field: CopyableField) => void;
}) {
  const fields: [CopyableField, ReactNode][] = [
    ...(username ? ([["username", <User key="u" />]] as [CopyableField, ReactNode][]) : []),
    ["password", <KeyRound key="p" />],
    ...(hasTotp ? ([["totp", <Clock key="t" />]] as [CopyableField, ReactNode][]) : []),
  ];
  return (
    <>
      {fields.map(([field, icon]) => (
        <Button
          key={field}
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-label={`Copy the ${FIELD_NAMES[field]} of ${label}`}
          title={`Copy ${FIELD_NAMES[field]}`}
          className="shrink-0 text-muted-foreground hover:text-foreground"
          onClick={() => onCopy(field)}
        >
          {icon}
        </Button>
      ))}
    </>
  );
}

function TotpBadge() {
  return (
    <Badge variant="secondary" className="px-1.5 py-0 text-[10px]">
      TOTP
    </Badge>
  );
}

function EntryList({
  tab,
  entries,
  fields,
  mainEntry,
  onFailed,
  onStatus,
}: {
  tab: number;
  entries: EntrySummary[];
  fields: PageFields;
  mainEntry?: string;
  onFailed: (view: View) => void;
  onStatus: (notice: Notice | undefined) => void;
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
    const why =
      !fields.login && !fields.totp
        ? "This page has no sign-in form. Copy what you need instead."
        : fields.login
          ? "This page has no sign-in form any more, or it changed. Open the popup again."
          : "This page changed, or keefast no longer gives this Entry's code here. Open the popup again.";
    onStatus({ title: "Nothing was filled.", detail: why });
  };

  const copy = async (entry: EntrySummary, field: CopyableField) => {
    onStatus(undefined);
    const copied = await ask({ type: "copy", tab, uuid: entry.uuid, field });
    onStatus(copied.ok ? copiedNotice(field, copied.value) : notice(copied.reason));
  };

  if (ordered.length === 0) {
    return twoFactor ? (
      <Message
        title="No Entry for this site has TOTP."
        detail="Set up TOTP on its Entry in keefast, or search keefast above."
      />
    ) : (
      <Message
        title="No Entries for this site."
        detail="Search keefast above, or sign in or sign up, and keefast offers to save it."
      />
    );
  }

  return (
    <ul className="-mx-1 space-y-0.5" aria-label="This site's Entries">
      {ordered.map((entry, index) => {
        const isMain = entry.uuid === mainUuid;
        const label = entry.name || entry.username;
        return (
          <li key={entry.uuid} className="flex items-center gap-0.5">
            <button
              type="button"
              data-row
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
                {entry.hasTotp && <TotpBadge />}
              </span>
              <span className="max-w-full truncate text-xs text-muted-foreground">
                {[entry.username, entry.group].filter(Boolean).join(" · ")}
              </span>
            </button>
            <CopyButtons
              label={label}
              username={entry.username}
              hasTotp={entry.hasTotp}
              onCopy={(field) => void copy(entry, field)}
            />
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
  );
}

/**
 * The Entries the search found in the paired Vaults, with their Vault and Group, URL and TOTP,
 * never their passwords. Each can have keefast copy its fields, naming no site; on a page with a
 * sign-in form, clicking one fills it there, which is the user's Access decision (ADR 0007).
 */
function Found({
  tab,
  query,
  fields,
  onStatus,
}: {
  tab: number;
  query: string;
  /** What the page has to fill; none on a tab the extension can't fill. */
  fields?: PageFields;
  onStatus: (notice: Notice | undefined) => void;
}) {
  const [found, setFound] = useState<FoundEntry[]>();
  const searched = useRef(0);
  const fills = fields !== undefined && (fields.login || fields.totp);

  useEffect(() => {
    const search = ++searched.current;
    setFound(undefined);
    const timer = setTimeout(async () => {
      const answer = await ask({ type: "search", tab, query });
      if (search !== searched.current) return;
      if (answer.ok) setFound(answer.value);
      else {
        setFound([]);
        onStatus(notice(answer.reason));
      }
    }, SEARCH_DELAY_MS);
    return () => clearTimeout(timer);
  }, [tab, query, onStatus]);

  const fill = async (entry: FoundEntry) => {
    onStatus(undefined);
    const filled = await ask({ type: "fill-found", tab, uuid: entry.uuid });
    if (filled.ok && filled.value) return window.close();
    onStatus(
      filled.ok
        ? {
            title: "Nothing was filled.",
            detail: "This page changed, or keefast no longer gives this Entry here.",
          }
        : notice(filled.reason),
    );
  };

  const copy = async (entry: FoundEntry, field: CopyableField) => {
    onStatus(undefined);
    const copied = await ask({ type: "copy", tab, uuid: entry.uuid, field, found: true });
    onStatus(copied.ok ? copiedNotice(field, copied.value) : notice(copied.reason));
  };

  if (found === undefined) return <p className="text-muted-foreground">Searching…</p>;
  if (found.length === 0) return <p className="text-muted-foreground">No Entries match.</p>;
  return (
    <ul className="-mx-1 space-y-0.5" aria-label="Entries found in keefast">
      {found.map((entry) => {
        const label = entry.name || entry.username;
        const where = [entry.vault, entry.group].filter(Boolean).join(" / ");
        const row = (
          <>
            <span className="flex max-w-full items-center gap-2 font-medium">
              <span className="truncate">{label}</span>
              {entry.hasTotp && <TotpBadge />}
            </span>
            {entry.username && (
              <span className="max-w-full truncate text-xs text-muted-foreground">
                {entry.username}
              </span>
            )}
            {entry.url && (
              <span className="max-w-full truncate text-xs text-muted-foreground">{entry.url}</span>
            )}
            {where && (
              <span className="max-w-full truncate text-xs text-muted-foreground">{where}</span>
            )}
          </>
        );
        const rowClass =
          "flex min-w-0 flex-1 flex-col items-start rounded-md px-2 py-1.5 text-left outline-none hover:bg-accent focus-visible:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50";
        return (
          <li key={entry.uuid} className="flex items-center gap-0.5">
            {fills ? (
              <button
                type="button"
                data-row
                title="Fill it on this page"
                onClick={() => void fill(entry)}
                className={rowClass}
              >
                {row}
              </button>
            ) : (
              // Nothing to fill here: the row only moves the focus to its copy buttons.
              <div data-row tabIndex={0} className={rowClass}>
                {row}
              </div>
            )}
            <CopyButtons
              label={label}
              username={entry.username}
              hasTotp={entry.hasTotp}
              onCopy={(field) => void copy(entry, field)}
            />
          </li>
        );
      })}
    </ul>
  );
}

/**
 * The Entries with a Card, on a payment form, for the user to pick one to fill into the page's
 * own payment fields: by name and Group only, never a Card's values, and never unpicked
 * (ADR 0010).
 */
function Cards({ tab }: { tab: number }) {
  const [cards, setCards] = useState<FoundEntry[]>();
  const [status, setStatus] = useState<Notice>();

  useEffect(() => {
    void ask({ type: "cards", tab, query: "" }).then((answer) => {
      if (answer.ok) setCards(answer.value ?? []);
      else {
        setCards([]);
        setStatus(notice(answer.reason));
      }
    });
  }, [tab]);

  const fill = async (card: FoundEntry) => {
    setStatus(undefined);
    const filled = await ask({ type: "fill-card", tab, uuid: card.uuid });
    if (filled.ok && filled.value) return window.close();
    setStatus(
      filled.ok
        ? {
            title: "Nothing was filled.",
            detail: "This page changed, or keefast was turned down for it.",
          }
        : notice(filled.reason),
    );
  };

  return (
    <section className="space-y-1.5 border-t pt-3" aria-label="Cards">
      <p className="font-medium">Fill a card</p>
      {cards === undefined ? (
        <p className="text-muted-foreground">Asking keefast for your cards…</p>
      ) : cards.length === 0 ? (
        <p className="text-muted-foreground">No Entries in keefast have a card.</p>
      ) : (
        <ul className="-mx-1 space-y-0.5">
          {cards.map((card) => (
            <li key={card.uuid}>
              <button
                type="button"
                data-row
                onClick={() => void fill(card)}
                className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left outline-none hover:bg-accent focus-visible:bg-accent focus-visible:ring-2 focus-visible:ring-ring/50"
              >
                <CreditCard className="size-4 shrink-0 text-muted-foreground" />
                <span className="min-w-0 flex-1 truncate font-medium">{card.name}</span>
                {card.group && (
                  <span className="max-w-[40%] truncate text-xs text-muted-foreground">
                    {card.group}
                  </span>
                )}
              </button>
            </li>
          ))}
        </ul>
      )}
      {status && <Message {...status} />}
    </section>
  );
}

/**
 * The generator: makes a password with keefast's generator settings, on any tab, shows it, has
 * keefast copy it, and fills it into the page's new password fields, when the page has them.
 */
function Generator({ tab, fields }: { tab: number; fields?: PageFields }) {
  const [password, setPassword] = useState<string>();
  const [status, setStatus] = useState<Notice>();
  const newPassword = fields?.newPassword === true;

  const generate = async () => {
    setStatus(undefined);
    const generated = await ask({ type: "generate", tab });
    if (generated.ok && generated.value !== null) return setPassword(generated.value);
    setPassword(undefined);
    if (!generated.ok && generated.reason === "denied") {
      setStatus({
        title: "keefast's generator settings can't make a password.",
        detail: "Change them in keefast.",
      });
    } else if (!generated.ok) {
      setStatus(notice(generated.reason));
    }
  };

  const fill = async () => {
    const filled = await ask({ type: "fill-generated", tab });
    if (filled.ok && filled.value) return window.close();
    setPassword(undefined);
    setStatus({
      title: "Nothing was filled.",
      detail: "This page has no new password field, or it changed. Open the popup again.",
    });
  };

  const copy = async () => {
    if (password === undefined) return;
    const copied = await ask({ type: "copy-generated", password });
    setStatus(
      copied.ok && copied.value
        ? {
            title: "keefast copied the password.",
            detail: "keefast clears it from the clipboard after its wait.",
          }
        : copied.ok
          ? { title: "Nothing was copied.", detail: "Make another password, and copy that." }
          : notice(copied.reason),
    );
  };

  return (
    <section className="space-y-2 border-t pt-3">
      {password === undefined ? (
        <Button
          autoFocus={newPassword}
          variant={newPassword ? "default" : "secondary"}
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
            {newPassword && (
              <Button autoFocus onClick={() => void fill()}>
                Fill
              </Button>
            )}
            <Button
              autoFocus={!newPassword}
              variant={newPassword ? "secondary" : "default"}
              onClick={() => void copy()}
            >
              <Copy />
              Copy
            </Button>
            <Button variant="secondary" onClick={() => void generate()}>
              <RefreshCw />
              Another
            </Button>
          </div>
          {fields && !newPassword && (
            <p className="text-muted-foreground">This page has no new password field to fill.</p>
          )}
        </>
      )}
      {status && <Message {...status} />}
    </section>
  );
}

/** The extension's settings, kept on this browser only. */
function Settings() {
  const [fieldIcons, setFieldIcons] = useState(false);
  const [onlyOnFocus, setOnlyOnFocus] = useState(false);
  const [addSite, setAddSite] = useState(true);
  const [autoSetMain, setAutoSetMain] = useState(true);
  const [copyTotp, setCopyTotp] = useState(false);

  useEffect(() => {
    void (async () => {
      setFieldIcons(await browser.permissions.contains(ALL_SITES));
      setOnlyOnFocus(await fieldIconsOnFocus.getValue());
      setAddSite(await addSiteOnPick.getValue());
      setAutoSetMain(await autoSetMainOnPick.getValue());
      setCopyTotp(await copyTotpOnFill.getValue());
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

  return (
    <section className="space-y-3 p-3">
      <Setting
        id="field-icons"
        label="Show keefast in sign-in fields"
        detail="Lets keefast see every page you open, to find their sign-in fields."
        checked={fieldIcons}
        onChange={(on) => void toggleFieldIcons(on)}
      />
      <HiddenSites />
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
      <Setting
        id="copy-totp"
        label="Copy the TOTP code after filling a login"
        detail="For the site's 2FA step. keefast copies it, and clears it from the clipboard after its wait."
        checked={copyTotp}
        onChange={(on) => {
          setCopyTotp(on);
          void copyTotpOnFill.setValue(on);
        }}
      />
    </section>
  );
}

/**
 * Every site keefast's icons were hidden on, each with Show again, so the user needn't go back
 * to a site to show them there. It reads and writes the extension's own storage only; on the
 * current tab's site, the service worker shows the icons in the page at once too.
 */
function HiddenSites() {
  const [sites, setSites] = useState<string[]>([]);
  const [current, setCurrent] = useState<{ tab: number; origin: string }>();

  useEffect(() => {
    void (async () => {
      setSites(await hiddenSites.getValue());
      const tab = await activeTab();
      if (tab?.id === undefined || !tab.url) return;
      try {
        setCurrent({ tab: tab.id, origin: new URL(tab.url).origin });
      } catch {
        // A tab whose URL isn't one: it has no site.
      }
    })();
  }, []);

  const showAgain = async (origin: string) => {
    if (current?.origin === origin) {
      await ask({ type: "show-on-site", tab: current.tab });
    } else {
      await hiddenSites.setValue((await hiddenSites.getValue()).filter((site) => site !== origin));
    }
    setSites((sites) => sites.filter((site) => site !== origin));
  };

  if (sites.length === 0) return null;
  // The current tab's site first: it is the one the user most likely came for.
  const ordered = [...sites].sort(
    (a, b) => Number(b === current?.origin) - Number(a === current?.origin),
  );
  return (
    <details className="text-muted-foreground" open={sites.includes(current?.origin ?? "")}>
      <summary className="cursor-pointer select-none">
        Hidden on {sites.length} {sites.length === 1 ? "site" : "sites"}
      </summary>
      <ul className="mt-1.5 space-y-1" aria-label="Sites keefast is hidden on">
        {ordered.map((origin) => (
          <li key={origin} className="flex items-center justify-between gap-2">
            <span className="truncate">{hostOf(origin)}</span>
            <Button
              size="xs"
              variant="secondary"
              aria-label={`Show again on ${hostOf(origin)}`}
              onClick={() => void showAgain(origin)}
            >
              Show again
            </Button>
          </li>
        ))}
      </ul>
    </details>
  );
}

function hostOf(origin: string): string {
  try {
    return new URL(origin).host || origin;
  } catch {
    return origin;
  }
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
