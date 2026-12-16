// The command palette, framed over the page by keefast's icon in a field, the shortcut or the
// context menu. It lists the site's Entries, its Main Entry first, searches the paired Vaults for
// others as the user types, and fills the one picked, or one field of it, or has keefast copy a
// field of it; it pins and unpins the site's Main Entry. Or, for a new password field, it shows a
// password from keefast's generator to fill; or, for a payment form, lists the Entries with a
// Card to fill one (ADR 0010). The user switches it between those three, and each Entry offers to
// fill only its username, password or TOTP code, or to have keefast copy one of them. Entries
// found by searching show their URL, Vault and Group. A generated password can be copied, by
// keefast, which clears it after its wait. It shows no passwords but a generated one, and no
// Card's values (ADR 0007).
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { browser } from "wxt/browser";
import {
  Clock,
  Copy,
  CreditCard,
  EyeOff,
  KeyRound,
  LoaderCircle,
  Pin,
  PinOff,
  RefreshCw,
  Search,
  User,
} from "lucide-react";
import { Badge } from "@/components/ui/badge";
import { Button } from "@/components/ui/button";
import {
  Command,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@/components/ui/command";
import { Input } from "@/components/ui/input";
import type { EntrySummary } from "@/companion";
import { explain } from "@/explain";
import type { CopyableField, FailureReason, FoundEntry } from "@/keefast";
import type {
  Answer,
  PaletteAnswers,
  PaletteMessage,
  PaletteRequest,
  PaletteStart,
  SwitchableMode,
} from "@/messages";
import type { FillPart } from "@/target-fill";

/** Proves to the service worker that keefast opened this palette. */
const token = location.hash.slice(1);

/** How long the user may pause typing before the Vaults are searched. */
const SEARCH_DELAY_MS = 150;

async function ask<R extends PaletteRequest>(
  request: R,
): Promise<Answer<PaletteAnswers[R["type"]]>> {
  const message: PaletteMessage = { type: "palette", token, request };
  const answer: Answer<PaletteAnswers[R["type"]]> | undefined = await browser.runtime
    .sendMessage(message)
    .catch(() => undefined);
  return answer ?? { ok: false, reason: "failed" };
}

const close = () => void ask({ type: "close" });

/** Whether an Entry listed for the site matches every word typed. */
function matches(entry: EntrySummary, query: string): boolean {
  const text = `${entry.name} ${entry.username} ${entry.group}`.toLowerCase();
  return query
    .toLowerCase()
    .split(/\s+/)
    .every((word) => text.includes(word));
}

type Problem = { title: string; detail?: string };

function problem(reason: FailureReason): Problem {
  const [title, detail] = explain(reason);
  return { title, detail };
}

export function Palette() {
  const [start, setStart] = useState<PaletteStart>();
  const [failed, setFailed] = useState<Problem>();

  useEffect(() => {
    void ask({ type: "open" }).then((answer) => {
      if (answer.ok) setStart(answer.value);
      else setFailed(problem(answer.reason));
    });
  }, []);

  const switchTo = useCallback(async (mode: SwitchableMode) => {
    setStart(undefined);
    const answer = await ask({ type: "switch", mode });
    if (answer.ok) setStart(answer.value);
    else setFailed(problem(answer.reason));
  }, []);

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") close();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, []);

  return (
    <div className="fixed inset-0 font-sans text-sm">
      <div
        className="absolute inset-0 bg-black/40 animate-in fade-in-0 duration-150"
        onClick={close}
        aria-hidden="true"
      />
      <div
        role="dialog"
        aria-modal="true"
        aria-label="keefast"
        className="relative mx-auto mt-[12vh] w-[min(640px,calc(100vw-2rem))] overflow-hidden rounded-xl border bg-popover text-popover-foreground shadow-2xl animate-in fade-in-0 zoom-in-95 slide-in-from-top-2 duration-150 ease-out"
      >
        {!failed && start && <Modes mode={start.mode} onSwitch={(mode) => void switchTo(mode)} />}
        {failed ? (
          <Message {...failed} />
        ) : !start ? (
          <Waiting />
        ) : start.mode === "generate" ? (
          <Generator site={start.site} />
        ) : start.mode === "payment" ? (
          <Cards start={start} />
        ) : (
          <Entries start={start} />
        )}
      </div>
    </div>
  );
}

const MODES: [SwitchableMode, string][] = [
  ["entries", "Entries"],
  ["generate", "New password"],
  ["payment", "Cards"],
];

/** Switches the palette between the site's Entries, a new password and Cards. */
function Modes({
  mode,
  onSwitch,
}: {
  mode: PaletteStart["mode"];
  onSwitch: (mode: SwitchableMode) => void;
}) {
  const shown = mode === "copy" ? "entries" : mode;
  return (
    <div className="flex gap-1 border-b px-2 py-1.5" role="tablist" aria-label="What to fill">
      {MODES.map(([value, label]) => (
        <Button
          key={value}
          type="button"
          role="tab"
          size="xs"
          variant={value === shown ? "secondary" : "ghost"}
          aria-selected={value === shown}
          // The list keeps the keyboard: these are for the mouse, and Tab.
          onMouseDown={(event) => event.preventDefault()}
          onClick={() => {
            if (value !== mode) onSwitch(value);
          }}
        >
          {label}
        </Button>
      ))}
    </div>
  );
}

function Waiting() {
  return (
    <div className="flex items-start gap-3 p-4">
      <LoaderCircle className="mt-0.5 size-4 shrink-0 animate-spin text-muted-foreground" />
      <div>
        <p className="font-medium">Asking keefast for this site's Entries…</p>
        <p className="text-muted-foreground">If keefast asks, allow this site there.</p>
      </div>
    </div>
  );
}

function Message({ title, detail }: Problem) {
  return (
    <div className="space-y-1 p-4">
      <p className="font-medium">{title}</p>
      {detail && <p className="text-muted-foreground">{detail}</p>}
    </div>
  );
}

function fieldLabel(field: "username" | "password" | "totp"): string {
  return field === "totp" ? "TOTP" : field;
}

/** Moves `mainUuid` to the top of `entries`, preserving the relative order of the others. */
function sortMainFirst(entries: EntrySummary[], mainUuid?: string): EntrySummary[] {
  if (!mainUuid) return entries;
  const index = entries.findIndex((entry) => entry.uuid === mainUuid);
  if (index <= 0) return entries;
  return [entries[index]!, ...entries.slice(0, index), ...entries.slice(index + 1)];
}

function Entries({ start }: { start: PaletteStart }) {
  const { site, entries, fillPart, copyField } = start;
  const isCopy = start.mode === "copy" && copyField !== undefined;
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<FoundEntry[]>([]);
  const [searching, setSearching] = useState(false);
  const [notice, setNotice] = useState<Problem>();
  const [filling, setFilling] = useState<string>();
  const [mainEntry, setMainEntry] = useState(start.mainEntry);
  const searched = useRef(0);

  const ordered = useMemo(() => sortMainFirst(entries, mainEntry), [entries, mainEntry]);
  const listed = useMemo(
    () => (query.trim() ? ordered.filter((entry) => matches(entry, query)) : ordered),
    [ordered, query],
  );
  const others = useMemo(() => {
    const forSite = new Set(entries.map(({ uuid }) => uuid));
    return found.filter(({ uuid }) => !forSite.has(uuid));
  }, [entries, found]);

  // The paired Vaults are searched as the user types: never for nothing typed.
  useEffect(() => {
    const search = ++searched.current;
    if (!query.trim()) {
      setFound([]);
      setSearching(false);
      return;
    }
    setSearching(true);
    const timer = setTimeout(async () => {
      const answer = await ask({ type: "search", query });
      if (search !== searched.current) return;
      setSearching(false);
      if (answer.ok) setFound(answer.value);
      else setNotice(problem(answer.reason));
    }, SEARCH_DELAY_MS);
    return () => clearTimeout(timer);
  }, [query]);

  const toggleMain = useCallback(
    async (uuid: string) => {
      const next = mainEntry === uuid ? null : uuid;
      const answer = await ask({ type: "set-main", uuid: next });
      if (answer.ok) setMainEntry(next ?? undefined);
      else setNotice(problem(answer.reason));
    },
    [mainEntry],
  );

  /**
   * Fills the Entry, or has keefast copy a field of it: what the palette was opened for, or the
   * secondary action the user chose on it.
   */
  const selectEntry = useCallback(
    async (uuid: string, isFound: boolean, action?: Action) => {
      setFilling(uuid);
      setNotice(undefined);
      const copying = action ? action.kind === "copy" : isCopy;
      const answer =
        action?.kind === "copy"
          ? await ask({ type: "copy", uuid, found: isFound, field: action.field })
          : action?.kind === "fill"
            ? await ask({ type: "fill", uuid, found: isFound, part: action.part })
            : isCopy
              ? await ask({ type: "copy", uuid, found: isFound })
              : await ask({ type: "fill", uuid, found: isFound });
      setFilling(undefined);
      // Once done, keefast closes the palette.
      if (!answer.ok) setNotice(problem(answer.reason));
      else if (!answer.value) {
        setNotice(
          copying
            ? {
                title: "Nothing was copied.",
                detail: "That field is empty, or keefast no longer allows it here.",
              }
            : {
                title: "Nothing was filled.",
                detail: "This page changed, or has no field for this Entry any more.",
              },
        );
      }
    },
    [isCopy],
  );

  const nothingForSite = entries.length === 0 && !query.trim();
  const siteHeading = isCopy
    ? `Copy ${fieldLabel(copyField)} for ${site}`
    : fillPart && fillPart !== "login"
      ? `Fill ${fieldLabel(fillPart)} for ${site}`
      : `For ${site}`;

  return (
    <Command shouldFilter={false} loop label={isCopy ? "Copy with keefast" : "Fill with keefast"}>
      <CommandInput
        autoFocus
        value={query}
        onValueChange={setQuery}
        placeholder="Search keefast for an Entry…"
        className="h-12"
      />
      <CommandList className="max-h-[min(360px,60vh)]">
        {notice && (
          <div className="border-b px-4 py-3" role="status">
            <p className="font-medium">{notice.title}</p>
            {notice.detail && <p className="text-muted-foreground">{notice.detail}</p>}
          </div>
        )}
        {nothingForSite && (
          <div className="flex items-center gap-2 px-4 py-3 text-muted-foreground">
            <Search className="size-4 shrink-0" />
            No Entries for {site}. Type to search all of keefast.
          </div>
        )}
        {listed.length > 0 && (
          <CommandGroup heading={siteHeading}>
            {listed.map((entry) => (
              <EntryItem
                key={entry.uuid}
                entry={entry}
                filling={filling === entry.uuid}
                isMain={entry.uuid === mainEntry}
                onToggleMain={() => void toggleMain(entry.uuid)}
                onSelect={() => void selectEntry(entry.uuid, false)}
                onAction={(action) => void selectEntry(entry.uuid, false, action)}
              />
            ))}
          </CommandGroup>
        )}
        {query.trim() && (
          <CommandGroup heading="Other Entries in keefast">
            {others.map((entry) => (
              <EntryItem
                key={entry.uuid}
                entry={entry}
                filling={filling === entry.uuid}
                onSelect={() => void selectEntry(entry.uuid, true)}
                onAction={(action) => void selectEntry(entry.uuid, true, action)}
              />
            ))}
            {others.length === 0 && (
              <p className="px-2 py-1.5 text-muted-foreground">
                {searching ? "Searching…" : "No other Entries match."}
              </p>
            )}
          </CommandGroup>
        )}
      </CommandList>
      <Footer site={site} action={isCopy ? "copy" : "fill"} />
    </Command>
  );
}

/** A secondary action on an Entry: filling only one of its fields, or copying one. */
type Action =
  | { kind: "fill"; part: Exclude<FillPart, "login"> }
  | { kind: "copy"; field: CopyableField };

const FIELD_NAMES: Record<CopyableField, string> = {
  username: "username",
  password: "password",
  totp: "TOTP code",
};

const FIELD_ICONS: Record<CopyableField, typeof User> = {
  username: User,
  password: KeyRound,
  totp: Clock,
};

/** Stops a click on a button inside an item from selecting the item. */
const keepItem = {
  onPointerDown: (event: { stopPropagation(): void }) => event.stopPropagation(),
  onMouseDown: (event: { stopPropagation(): void }) => event.stopPropagation(),
};

/** The buttons that fill only one field of an Entry, or have keefast copy one. */
function Actions({
  label,
  entry,
  onAction,
}: {
  label: string;
  entry: EntrySummary | FoundEntry;
  onAction: (action: Action) => void;
}) {
  const fields: CopyableField[] = [
    ...(entry.username ? (["username"] as const) : []),
    "password",
    ...(entry.hasTotp ? (["totp"] as const) : []),
  ];
  const group = (kind: Action["kind"], verb: string, describe: (field: string) => string) => (
    <span className="flex items-center" role="group" aria-label={`${verb} only one field`}>
      <span className="px-1 text-[10px] text-muted-foreground" aria-hidden="true">
        {verb}
      </span>
      {fields.map((field) => {
        const Icon = FIELD_ICONS[field];
        const name = `${describe(FIELD_NAMES[field])} of ${label}`;
        const action: Action = kind === "fill" ? { kind, part: field } : { kind, field };
        return (
          <Button
            key={field}
            type="button"
            variant="ghost"
            size="icon-xs"
            aria-label={name}
            title={describe(FIELD_NAMES[field])}
            className="text-muted-foreground hover:text-foreground"
            {...keepItem}
            onClick={(event) => {
              event.stopPropagation();
              onAction(action);
            }}
          >
            <Icon />
          </Button>
        );
      })}
    </span>
  );
  return (
    <span className="flex shrink-0 items-center gap-1 opacity-60 group-data-[selected=true]:opacity-100 hover:opacity-100">
      {group("fill", "Fill", (field) => `Fill only the ${field}`)}
      {group("copy", "Copy", (field) => `Copy the ${field}`)}
    </span>
  );
}

function EntryItem({
  entry,
  filling,
  isMain = false,
  onToggleMain,
  onSelect,
  onAction,
}: {
  entry: EntrySummary | FoundEntry;
  filling: boolean;
  isMain?: boolean;
  onToggleMain?: () => void;
  onSelect: () => void;
  onAction?: (action: Action) => void;
}) {
  const label = entry.name || entry.username;
  const url = "url" in entry ? entry.url : "";
  const where = "vault" in entry ? [entry.vault, entry.group].filter(Boolean).join(" / ") : entry.group;
  return (
    <CommandItem value={entry.uuid} onSelect={onSelect} className="group gap-3 py-2">
      {filling ? <LoaderCircle className="animate-spin" /> : <KeyRound />}
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span className="truncate font-medium">{label}</span>
          {isMain && (
            <Badge variant="secondary" className="px-1.5 py-0 text-[10px]">
              Main
            </Badge>
          )}
          {entry.hasTotp && (
            <Badge variant="secondary" className="px-1.5 py-0 text-[10px]">
              TOTP
            </Badge>
          )}
        </div>
        {entry.username && (
          <div className="truncate text-xs text-muted-foreground">{entry.username}</div>
        )}
        {url && <div className="truncate text-xs text-muted-foreground">{url}</div>}
      </div>
      {where && (
        <span className="max-w-[30%] truncate text-xs text-muted-foreground">{where}</span>
      )}
      {onAction && <Actions label={label} entry={entry} onAction={onAction} />}
      {onToggleMain && (
        <Button
          type="button"
          variant="ghost"
          size="icon-xs"
          aria-pressed={isMain}
          aria-label={isMain ? `Unpin ${label} as Main Entry` : `Pin ${label} as Main Entry`}
          title={isMain ? "Unpin Main Entry" : "Pin as Main Entry"}
          className={
            isMain
              ? "text-foreground"
              : "text-muted-foreground opacity-60 hover:opacity-100 focus-visible:opacity-100"
          }
          onPointerDown={(event) => event.stopPropagation()}
          onMouseDown={(event) => event.stopPropagation()}
          onClick={(event) => {
            event.stopPropagation();
            onToggleMain();
          }}
        >
          {isMain ? <PinOff /> : <Pin />}
        </Button>
      )}
    </CommandItem>
  );
}

/**
 * The Entries with a Card, for a payment form: all of them, and those matching what the user
 * types. Picking one fills it; when the form is in a frame from elsewhere, the palette says so
 * first, since the Card goes there too.
 */
function Cards({ start }: { start: PaletteStart }) {
  const { site, frame } = start;
  const [query, setQuery] = useState("");
  const [cards, setCards] = useState<FoundEntry[]>();
  const [notice, setNotice] = useState<Problem>();
  const [filling, setFilling] = useState<string>();
  const searched = useRef(0);

  useEffect(() => {
    const search = ++searched.current;
    const timer = setTimeout(
      async () => {
        const answer = await ask({ type: "cards", query });
        if (search !== searched.current) return;
        if (answer.ok) setCards(answer.value);
        else setNotice(problem(answer.reason));
      },
      query ? SEARCH_DELAY_MS : 0,
    );
    return () => clearTimeout(timer);
  }, [query]);

  const fill = useCallback(async (uuid: string) => {
    setFilling(uuid);
    setNotice(undefined);
    const answer = await ask({ type: "fill-card", uuid });
    setFilling(undefined);
    // Once filled, keefast closes the palette.
    if (!answer.ok) setNotice(problem(answer.reason));
    else if (!answer.value) {
      setNotice({
        title: "Nothing was filled.",
        detail: "This page changed, or keefast was turned down for it.",
      });
    }
  }, []);

  return (
    <Command shouldFilter={false} loop label="Fill a card with keefast">
      <CommandInput
        autoFocus
        value={query}
        onValueChange={setQuery}
        placeholder="Search keefast for a card…"
        className="h-12"
      />
      <CommandList className="max-h-[min(360px,60vh)]">
        {frame && (
          <div className="border-b px-4 py-3" role="note">
            <p className="font-medium">The card fields are in a frame from {frame}.</p>
            <p className="text-muted-foreground">
              The card you pick is filled there and on {site}, and nowhere else.
            </p>
          </div>
        )}
        {notice && (
          <div className="border-b px-4 py-3" role="status">
            <p className="font-medium">{notice.title}</p>
            {notice.detail && <p className="text-muted-foreground">{notice.detail}</p>}
          </div>
        )}
        {cards === undefined ? (
          <div className="flex items-center gap-2 px-4 py-3 text-muted-foreground">
            <LoaderCircle className="size-4 shrink-0 animate-spin" />
            Asking keefast for your cards…
          </div>
        ) : cards.length === 0 ? (
          <div className="flex items-center gap-2 px-4 py-3 text-muted-foreground">
            <Search className="size-4 shrink-0" />
            {query.trim() ? "No cards match." : "No Entries in keefast have a card."}
          </div>
        ) : (
          <CommandGroup heading={`Fill a card on ${site}`}>
            {cards.map((card) => (
              <CommandItem
                key={card.uuid}
                value={card.uuid}
                onSelect={() => void fill(card.uuid)}
                className="gap-3 py-2"
              >
                {filling === card.uuid ? <LoaderCircle className="animate-spin" /> : <CreditCard />}
                <span className="min-w-0 flex-1 truncate font-medium">{card.name}</span>
                {card.group && (
                  <span className="max-w-[40%] truncate text-xs text-muted-foreground">
                    {card.group}
                  </span>
                )}
              </CommandItem>
            ))}
          </CommandGroup>
        )}
      </CommandList>
      <Footer site={site} />
    </Command>
  );
}

/** Keys to use, and hiding keefast on the site: out of the list, so Enter never picks it. */
function Footer({ site, action = "fill" }: { site: string; action?: string }) {
  return (
    <div className="flex items-center gap-3 border-t px-3 py-1.5 text-xs text-muted-foreground">
      <Button
        variant="ghost"
        size="sm"
        className="-ml-2 h-7 px-2 text-xs text-muted-foreground"
        onClick={() => void ask({ type: "hide-site" })}
      >
        <EyeOff />
        Don't show on {site}
      </Button>
      <span className="ml-auto">
        <Key>↑</Key>
        <Key>↓</Key> to move
      </span>
      <span>
        <Key>Enter</Key> to {action}
      </span>
      <span>
        <Key>Esc</Key> to close
      </span>
    </div>
  );
}

function Key({ children }: { children: string }) {
  return (
    <kbd className="mx-0.5 rounded border bg-muted px-1 font-sans text-[10px] text-foreground">
      {children}
    </kbd>
  );
}

/** A password from keefast's generator, shown for the user to fill or make another. */
function Generator({ site }: { site: string }) {
  const [password, setPassword] = useState<string>();
  const [notice, setNotice] = useState<Problem>();
  const [busy, setBusy] = useState(false);
  const fillButton = useRef<HTMLButtonElement>(null);
  /** How many passwords keefast made, so Fill takes focus after each. */
  const [made, setMade] = useState(0);
  /** Whether Fill takes the focus after the next password: not while the user changes a length. */
  const focusFill = useRef(true);
  /** The length the user typed, applied once they pause; empty for keefast's own. */
  const [lengthText, setLengthText] = useState("");
  const [length, setLength] = useState<number>();
  /** Symbols or none for this password; undefined for what keefast's settings say. */
  const [symbols, setSymbols] = useState<boolean>();

  useEffect(() => {
    const timer = setTimeout(() => {
      const typed = Number.parseInt(lengthText, 10);
      setLength(Number.isFinite(typed) && typed > 0 ? typed : undefined);
    }, SEARCH_DELAY_MS * 2);
    return () => clearTimeout(timer);
  }, [lengthText]);

  const generate = useCallback(async () => {
    setBusy(true);
    setNotice(undefined);
    const answer = await ask({
      type: "generate",
      ...(length !== undefined ? { length } : {}),
      ...(symbols !== undefined ? { symbols } : {}),
    });
    setBusy(false);
    if (answer.ok) {
      setPassword(answer.value);
      setMade((made) => made + 1);
    } else if (answer.reason === "denied") {
      setPassword(undefined);
      setNotice(
        length !== undefined || symbols !== undefined
          ? { title: "keefast can't make a password like that.", detail: "Try another length." }
          : {
              title: "keefast's generator settings can't make a password.",
              detail: "Change them in keefast.",
            },
      );
    } else {
      setNotice(problem(answer.reason));
    }
  }, [length, symbols]);

  useEffect(() => void generate(), [generate]);

  // Only once React has rendered Fill enabled: a disabled button doesn't take focus, and Enter
  // then wouldn't fill.
  useEffect(() => {
    if (made > 0 && focusFill.current) fillButton.current?.focus();
  }, [made]);

  const copy = async () => {
    if (!password) return;
    setNotice(undefined);
    const answer = await ask({ type: "copy-generated", password });
    if (!answer.ok) setNotice(problem(answer.reason));
    else if (answer.value) {
      setNotice({
        title: "keefast copied the password.",
        detail: "keefast clears it from the clipboard after its wait.",
      });
    } else {
      setNotice({ title: "Nothing was copied.", detail: "Make another password, and copy that." });
    }
  };

  const fill = async () => {
    setBusy(true);
    const answer = await ask({ type: "fill-generated" });
    setBusy(false);
    // Once filled, keefast closes the palette.
    if (!answer.ok) setNotice(problem(answer.reason));
    else if (!answer.value) {
      setNotice({
        title: "Nothing was filled.",
        detail: "This page has no new password field any more, or it changed.",
      });
    }
  };

  return (
    <div className="space-y-3 p-4">
      <div>
        <p className="font-medium">New password for {site}</p>
        <p className="text-muted-foreground">Made with your generator settings in keefast.</p>
      </div>
      <Input
        readOnly
        value={password ?? ""}
        placeholder={busy ? "Generating…" : ""}
        aria-label="Generated password"
        spellCheck={false}
        className="font-mono"
        onFocus={(event) => event.currentTarget.select()}
      />
      <div className="flex items-center gap-4 text-xs text-muted-foreground">
        <label className="flex items-center gap-2">
          Length
          <Input
            type="number"
            inputMode="numeric"
            min={1}
            value={lengthText}
            placeholder="keefast's"
            aria-label="Length"
            className="h-7 w-24 text-xs"
            onFocus={() => (focusFill.current = false)}
            onChange={(event) => setLengthText(event.currentTarget.value)}
          />
        </label>
        <label className="flex items-center gap-2">
          Symbols
          <select
            aria-label="Symbols"
            className="h-7 rounded-md border bg-transparent px-1 text-xs text-foreground"
            value={symbols === undefined ? "settings" : symbols ? "with" : "without"}
            onFocus={() => (focusFill.current = false)}
            onChange={(event) => {
              const value = event.currentTarget.value;
              setSymbols(value === "settings" ? undefined : value === "with");
            }}
          >
            <option value="settings">As in keefast</option>
            <option value="with">With symbols</option>
            <option value="without">Without symbols</option>
          </select>
        </label>
        <span>Only for this password.</span>
      </div>
      {notice && (
        <div role="status">
          <p className="font-medium">{notice.title}</p>
          {notice.detail && <p className="text-muted-foreground">{notice.detail}</p>}
        </div>
      )}
      <div className="flex items-center gap-2">
        <Button ref={fillButton} disabled={busy || !password} onClick={() => void fill()}>
          Fill
        </Button>
        <Button variant="secondary" disabled={busy || !password} onClick={() => void copy()}>
          <Copy />
          Copy
        </Button>
        <Button
          variant="secondary"
          disabled={busy}
          onClick={() => {
            focusFill.current = true;
            void generate();
          }}
        >
          <RefreshCw />
          Another
        </Button>
        <Button
          variant="ghost"
          className="ml-auto text-muted-foreground"
          onClick={() => void ask({ type: "hide-site" })}
        >
          <EyeOff />
          Don't show on {site}
        </Button>
      </div>
    </div>
  );
}
