// Vault browser C's inspector: the Entry's hero, the username / password / TOTP tiles, and its
// Overview, Fields, Files, History and Access tabs.
//
// A revealed password shows whole across the tiles, coloured as the password generator colours
// one, and in Large Type on request. Links in the notes and the other URLs open through the
// backend, which opens only `http:` and `https:` addresses; the notes are rendered as text, their
// links as buttons, never as HTML. Every copy goes through keefast's clipboard.

import { type ReactNode, useEffect, useRef, useState } from "react";
import {
  ArchiveRestore, ArrowUpRight, Copy, Ellipsis, Eye, EyeOff, FileKey, FileText, Folder, Globe, KeyRound, Maximize2, Pencil, Plus,
  Settings2, Timer, Trash2, User, X,
} from "lucide-react";

import { api, errorMessage } from "@/api";
import type { CopyTarget, EntryDetail as Entry, EntryLink, TotpCodeView } from "@/bindings";
import { useGroups, useTotpCode } from "@/api/queries";
import {
  Badge, Button, colorVar, GroupIcon, Kbd, Menu, MenuContent, MenuItem, MenuSeparator, MenuTrigger, StrengthMeter, Tabs,
  TabsContent, TabsList, TabsTrigger, toast,
} from "@/kit";
import { describeExpiry, formatDate, formatDateTime, formatSize, hostOf, linkRuns } from "@/lib/format";
import { SHORTCUTS } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { HistoryTab } from "@/screens/entry-history/HistoryTab";
import { openHistory, useShowHistoryCommand } from "@/screens/entry-history/open";
import { FacetCommands } from "@/screens/plugins/commands";
import { FacetSection } from "@/screens/plugins/FacetSection";
import { splitCode } from "@/screens/totp/totp";
import { TotpSetupPanel } from "@/screens/totp/TotpSetup";
import { useAppCommand } from "@/shell/commands";
import { useKeysActive } from "@/shell/hooks";
import { COLOR_NAMES, findGroup } from "@/shell/Sidebar";
import { useShell } from "@/shell/state";
import { useTagColor } from "@/shell/tagColors";
import { showView } from "@/shell/view";

import { copyField, deleteEntry, openUrl, restoreEntries } from "./actions";
import { EntryAvatar } from "./EntryList";
import { DROPDOWN_MENU, EntryManageItems } from "./EntryMenuItems";
import { type CopyHandler, FieldRow, selectsTextIn } from "./FieldRow";
import { ColouredPassword, LargeType } from "./LargeType";

const MASK = "••••••••••••";
/** How long a copied field shows "Copied". */
const FLASH_MS = 1200;
const UNREADABLE_TOTP = "Can't be read · Set up again";

type Tab = "overview" | "fields" | "files" | "history" | "access";

export function EntryDetail({ entry }: { entry: Entry }) {
  const { actions } = useShell();
  const keysActive = useKeysActive();
  const [tab, setTab] = useState<Tab>("overview");
  const [password, setPassword] = useState<string | null>(null);
  // The password shown in Large Type, while it is.
  const [large, setLarge] = useState<string | null>(null);
  const [copied, setCopied] = useState<string | null>(null);
  const [totpSetup, setTotpSetup] = useState(false);
  const flash = useRef<ReturnType<typeof setTimeout>>(undefined);
  const totp = useTotpCode(entry.vault, entry.id, entry.totp?.status === "ready");

  // A revealed password goes when the window is left.
  useEffect(() => {
    const hide = () => setPassword(null);
    window.addEventListener("blur", hide);
    return () => {
      window.removeEventListener("blur", hide);
      clearTimeout(flash.current);
    };
  }, []);

  const copy = async (field: CopyTarget, what: string, key: string) => {
    if (await copyField(entry.vault, entry.id, field, what)) {
      setCopied(key);
      clearTimeout(flash.current);
      flash.current = setTimeout(() => setCopied(null), FLASH_MS);
    }
  };
  const togglePassword = async () => {
    try {
      setPassword(password === null ? await api.revealPassword(entry.vault, entry.id) : null);
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  const showLargeType = async () => {
    try {
      setLarge(await api.revealPassword(entry.vault, entry.id));
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };

  const hasTotp = entry.totp?.status === "ready";
  useAppCommand(
    { id: "copyUsername", title: "Copy username", section: "Entry", icon: User, shortcut: SHORTCUTS.copyUsername, enabled: !!entry.username, run: () => void copy({ kind: "username" }, "Username", "username") },
    keysActive,
  );
  useAppCommand(
    {
      id: "copyPassword",
      title: "Copy password",
      section: "Entry",
      icon: KeyRound,
      shortcut: SHORTCUTS.copyPassword,
      enabled: entry.hasPassword,
      // Ctrl C copies the text the user selected, when there is some.
      when: () => !window.getSelection()?.toString(),
      run: () => void copy({ kind: "password" }, "Password", "password"),
    },
    keysActive,
  );
  useAppCommand(
    { id: "copyTotp", title: "Copy TOTP code", section: "Entry", icon: Timer, shortcut: SHORTCUTS.copyTotp, enabled: hasTotp, run: () => void copy({ kind: "totp" }, "TOTP code", "totp") },
    keysActive,
  );
  useAppCommand(
    {
      id: "editEntry",
      title: "Edit Entry",
      section: "Entry",
      icon: Pencil,
      shortcut: SHORTCUTS.edit,
      // Enter on a button presses it rather than editing.
      when: (event) => !(event.target instanceof Element && event.target.closest("button, a, [role=button], [role=tab], [role=menuitem]")),
      run: actions.editEntry,
    },
    keysActive,
  );
  useAppCommand(
    {
      id: "revealPassword",
      title: password === null ? "Show password" : "Hide password",
      section: "Entry",
      icon: password === null ? Eye : EyeOff,
      shortcut: SHORTCUTS.revealPassword,
      enabled: entry.hasPassword,
      run: () => void togglePassword(),
    },
    keysActive,
  );
  useAppCommand({ id: "largeType", title: "Show password in Large Type", section: "Entry", icon: Maximize2, enabled: entry.hasPassword, run: () => void showLargeType() }, keysActive);
  useShowHistoryCommand(actions, keysActive);
  useAppCommand({ id: "openUrl", title: "Open URL", section: "Entry", icon: Globe, enabled: !!entry.url, run: () => openUrl(entry.vault, entry.id) }, keysActive);

  const location = entry.groupPath.length > 1 ? `${entry.vaultName} / ${entry.groupPath[entry.groupPath.length - 1]}` : entry.vaultName;

  return (
    <div className="vb-detail-scroll">
      <FacetCommands entry={entry} active={keysActive} onCopy={copy} />
      <Tabs value={tab} onValueChange={(value) => setTab(value as Tab)}>
        <div className="C-insp-top">
          <div className="C-hero">
            <EntryAvatar entry={entry} size={48} />
            <div className="min-w-0 flex-1 pt-0.5">
              <h1 className="vb-title truncate selectable">{entry.title}</h1>
              <div className="sub">
                {entry.url && (
                  <>
                    <button type="button" className="vb-link truncate text-fg-1" onClick={() => openUrl(entry.vault, entry.id)}>
                      {hostOf(entry.url)}
                      <ArrowUpRight />
                    </button>
                    <span>·</span>
                  </>
                )}
                <span className="truncate">{location}</span>
                {entry.expired && <Badge tone="danger" className="ml-0.5">Expired</Badge>}
              </div>
            </div>
            {entry.inRecycleBin && (
              <Button variant="secondary" size="sm" onClick={() => restoreEntries([{ vault: entry.vault, entry: entry.id }], actions, entry.title)}>
                <ArchiveRestore /> Restore
              </Button>
            )}
            <Button variant="secondary" size="sm" shortcut="edit" onClick={actions.editEntry}>
              <Pencil /> Edit
            </Button>
            <EntryMenu entry={entry} onDelete={() => void deleteEntry(entry.vault, entry.id, actions)} onEdit={actions.editEntry} onHistory={() => openHistory(actions)} />
          </div>
          <div className="C-quick">
            <QuickTile
              label="Username"
              icon={<User className="ico-sm" />}
              shortcut="copyUsername"
              copied={copied === "username"}
              onCopy={entry.username ? () => void copy({ kind: "username" }, "Username", "username") : undefined}
            >
              {entry.username ? <span className="truncate selectable">{entry.username}</span> : <span className="subtle">None</span>}
            </QuickTile>
            <QuickTile
              label="Password"
              icon={<KeyRound className="ico-sm" />}
              shortcut="copyPassword"
              copied={copied === "password"}
              onCopy={entry.hasPassword ? () => void copy({ kind: "password" }, "Password", "password") : undefined}
              wide={password !== null}
              extra={
                entry.hasPassword && (
                  <span className="eye vb-pw-acts">
                    <button type="button" className="btn ghost sm icon" aria-label="Show in Large Type" title="Large Type" onClick={() => void showLargeType()}>
                      <Maximize2 />
                    </button>
                    <button
                      type="button"
                      className="btn ghost sm icon"
                      aria-label={password === null ? "Show password" : "Hide password"}
                      title={password === null ? "Show" : "Hide"}
                      onClick={() => void togglePassword()}
                    >
                      {password === null ? <Eye /> : <EyeOff />}
                    </button>
                  </span>
                )
              }
            >
              {!entry.hasPassword ? (
                <span className="subtle">None</span>
              ) : password === null ? (
                <span className="vb-pw masked">{MASK}</span>
              ) : (
                <span className="vb-pw-shown selectable" aria-label="Password">
                  <ColouredPassword password={password} />
                </span>
              )}
            </QuickTile>
            {entry.totp?.status === "ready" ? (
              <QuickTile
                label="TOTP"
                icon={<Timer className="ico-sm" />}
                shortcut="copyTotp"
                copied={copied === "totp"}
                onCopy={() => void copy({ kind: "totp" }, "TOTP code", "totp")}
                open={totpSetup}
                aside={totp.data && <NextTotpCode code={totp.data.next} copied={copied === "nextTotp"} onCopy={() => void copy({ kind: "nextTotp" }, "Next TOTP code", "nextTotp")} />}
                extra={
                  <button
                    type="button"
                    className={cn("btn ghost sm icon eye tt-tile-btn", totpSetup && "is-on")}
                    aria-label="TOTP settings"
                    aria-expanded={totpSetup}
                    title="TOTP…"
                    onClick={() => setTotpSetup(!totpSetup)}
                  >
                    <Settings2 />
                  </button>
                }
              >
                {totp.data ? <TotpCode code={totp.data.code} remaining={totp.data.remaining} period={totp.data.period} /> : <span className="subtle">…</span>}
              </QuickTile>
            ) : (
              <button
                type="button"
                className={cn("C-qt is-setup is-action", totpSetup && "is-open")}
                aria-expanded={totpSetup}
                title={entry.totp?.status === "unreadable" ? `${UNREADABLE_TOTP}\n${entry.totp.reason}` : undefined}
                onClick={() => setTotpSetup(!totpSetup)}
              >
                <span className="k">
                  <Timer className="ico-sm" /> TOTP
                </span>
                <span className="v subtle">
                  {entry.totp?.status === "unreadable" ? (
                    // In a span of its own: the tile's ellipsis doesn't show on bare text in a flex box.
                    <span className="truncate">{UNREADABLE_TOTP}</span>
                  ) : (
                    <>
                      <Plus className="ico-sm" /> Set up TOTP
                    </>
                  )}
                </span>
              </button>
            )}
          </div>
          {large !== null && <LargeType title={entry.title} password={large} vault={entry.vault} onClose={() => setLarge(null)} />}
          {totpSetup && (
            <TotpSetupPanel
              title={entry.totp ? "TOTP settings" : "Set up TOTP"}
              load={entry.totp?.status === "ready" ? () => api.revealTotpSetup(entry.vault, entry.id) : undefined}
              onSave={async (setup) => {
                await api.setTotp(entry.vault, entry.id, setup);
                setTotpSetup(false);
                toast(entry.totp ? "TOTP settings saved" : `TOTP set up for ${entry.title}`, { icon: "check" });
              }}
              onRemove={
                entry.totp
                  ? async () => {
                      await api.removeTotp(entry.vault, entry.id);
                      setTotpSetup(false);
                      toast(<>TOTP removed<span className="subtle"> · the earlier version keeps it in History</span></>, { icon: Timer });
                    }
                  : undefined
              }
              onClose={() => setTotpSetup(false)}
            />
          )}
          <TabsList className="C-tabs mt-5">
            <TabsTrigger value="overview">Overview</TabsTrigger>
            <TabsTrigger value="fields" count={shownCustomFields(entry).length}>Fields</TabsTrigger>
            <TabsTrigger value="files" count={entry.attachments.length}>Files</TabsTrigger>
            <TabsTrigger value="history" count={entry.historyCount}>History</TabsTrigger>
            <TabsTrigger value="access" count={entry.rememberedAccess.length}>Access</TabsTrigger>
          </TabsList>
        </div>
        <div className="C-pane">
          <TabsContent value="overview">
            <Overview entry={entry} copied={copied} onCopy={copy} />
          </TabsContent>
          <TabsContent value="fields">
            <Fields entry={entry} copied={copied} onCopy={copy} />
          </TabsContent>
          <TabsContent value="files">
            <Files entry={entry} />
          </TabsContent>
          <TabsContent value="history">
            <HistoryTab entry={entry} />
          </TabsContent>
          <TabsContent value="access">
            <Access entry={entry} />
          </TabsContent>
        </div>
      </Tabs>
    </div>
  );
}

function EntryMenu({ entry, onDelete, onEdit, onHistory }: { entry: Entry; onDelete: () => void; onEdit: () => void; onHistory: () => void }) {
  return (
    <Menu>
      <MenuTrigger asChild>
        <button type="button" className="btn ghost sm icon" aria-label="More">
          <Ellipsis />
        </button>
      </MenuTrigger>
      <MenuContent align="end" className="min-w-[200px]">
        <EntryManageItems menu={DROPDOWN_MENU} entry={entry} onEdit={onEdit} onHistory={onHistory} />
        <MenuSeparator />
        <MenuItem icon={<Globe />} disabled={!entry.url} onSelect={() => openUrl(entry.vault, entry.id)}>
          Open URL
        </MenuItem>
        <MenuItem icon={<Copy />} disabled={!entry.url} onSelect={() => void copyField(entry.vault, entry.id, { kind: "url" }, "URL")}>
          Copy URL
        </MenuItem>
        <MenuSeparator />
        <MenuItem icon={<Trash2 />} shortcut="deleteEntry" danger onSelect={onDelete}>
          {entry.deletesForGood ? "Delete for good…" : "Delete"}
        </MenuItem>
      </MenuContent>
    </Menu>
  );
}

/** Username, Password or TOTP above the tabs: a click copies it, unless it ends a drag that
 * selected some of the value. */
export function QuickTile({
  label,
  icon,
  shortcut,
  copied,
  onCopy,
  extra,
  aside,
  open,
  wide,
  children,
}: {
  label: string;
  icon: ReactNode;
  /** The keys that copy it, or the name of their shortcut ("copyPassword"). */
  shortcut: string;
  copied: boolean;
  onCopy?: () => void;
  extra?: ReactNode;
  /** At the end of the label's line: the TOTP's next code. */
  aside?: ReactNode;
  /** Its setup is expanded under the tiles. */
  open?: boolean;
  /** Across the whole row, its value wrapping: a revealed password, shown whole. */
  wide?: boolean;
  children: ReactNode;
}) {
  // A div with a button role: the eye inside is a button of its own.
  return (
    <div
      role="button"
      tabIndex={onCopy ? 0 : -1}
      aria-label={`Copy ${label.toLowerCase()}`}
      aria-disabled={!onCopy}
      className={cn("C-qt", copied && "is-copied", open && "is-open", wide && "is-wide")}
      onClick={(event) => {
        if ((event.target as Element).closest(".eye")) return;
        if (selectsTextIn(event.currentTarget)) return;
        onCopy?.();
      }}
      onKeyDown={(event) => {
        if ((event.key === "Enter" || event.key === " ") && event.target === event.currentTarget) {
          event.preventDefault();
          onCopy?.();
        }
      }}
    >
      <span className="k">
        {icon} {label} {onCopy && <Kbd combo={shortcut} />}
        {aside}
      </span>
      <span className="v">{children}</span>
      {extra}
    </div>
  );
}

function TotpCode({ code, remaining, period }: { code: string; remaining: number; period: number }) {
  const [left, setLeft] = useState(remaining);
  useEffect(() => {
    setLeft(remaining);
    const timer = setInterval(() => setLeft((value) => Math.max(0, value - 1)), 1000);
    return () => clearInterval(timer);
  }, [code, remaining]);
  const half = Math.ceil(code.length / 2);
  return (
    <span className={cn("vb-totp", left <= 5 && "is-low")}>
      <span className="ring" style={{ "--p": left / period } as React.CSSProperties} />
      <span className="code">
        {code.slice(0, half)} {code.slice(half)}
      </span>
      <span className="left">{left}s</span>
    </span>
  );
}

/** The code after the one shown (TOTP B's "Next 771 204"), on the tile's label line: beside the
 * countdown it would crowd the tile's settings button. A click copies it, about to be valid. */
function NextTotpCode({ code, copied, onCopy }: Pick<TotpCodeView, "code"> & { copied: boolean; onCopy: () => void }) {
  return (
    <button
      type="button"
      className={cn("vb-totp-next", copied && "is-copied")}
      title="Copy the code after this one"
      aria-label="Copy the next TOTP code"
      onClick={(event) => {
        event.stopPropagation();
        onCopy();
      }}
      onKeyDown={(event) => event.stopPropagation()}
    >
      {copied ? "Copied" : <><span className="lbl">Next </span><span className="mono">{splitCode(code).join(" ")}</span></>}
    </button>
  );
}

/** Notes as text, with their `http:` and `https:` addresses as buttons that open them. */
function Notes({ text, onOpen }: { text: string; onOpen: (url: string) => void }) {
  return (
    <>
      {linkRuns(text).map((run, index) =>
        run.link ? (
          <button key={index} type="button" className="vb-note-link" title={`Open ${run.text}`} onClick={() => onOpen(run.text)}>
            {run.text}
          </button>
        ) : (
          <span key={index}>{run.text}</span>
        ),
      )}
    </>
  );
}

function Overview({ entry, copied, onCopy }: { entry: Entry; copied: string | null; onCopy: CopyHandler }) {
  const { actions } = useShell();
  const expiry = describeExpiry(entry.expires, entry.expired);
  const colorOf = useTagColor();
  const open = (link: EntryLink) => openUrl(entry.vault, entry.id, link);
  const here = { vault: entry.vault, entry: entry.id };
  const removeTag = async (tag: string) => {
    try {
      await api.removeTag(entry.vault, entry.id, tag);
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  return (
    <>
      {entry.facets.map((facet) => (
        <FacetSection key={`${facet.plugin}:${facet.facet}`} entry={entry} facet={facet} copied={copied} onCopy={onCopy} />
      ))}
      <div className="vb-fields">
        <FieldRow label="URL" copied={copied === "url"} onCopy={entry.url ? () => void onCopy({ kind: "url" }, "URL", "url") : undefined}>
          {entry.url ? (
            <button type="button" className="vb-link truncate" onClick={() => openUrl(entry.vault, entry.id)}>
              <span className="truncate">{entry.url}</span>
              <ArrowUpRight />
            </button>
          ) : (
            <span className="subtle">None</span>
          )}
        </FieldRow>
        {entry.additionalUrls.map((url, index) => (
          <FieldRow
            key={index}
            label="Also for"
            copied={copied === `url:${index}`}
            onCopy={() => void onCopy({ kind: "additionalUrl", index }, "URL", `url:${index}`)}
          >
            <button type="button" className="vb-link truncate" title={`Open ${url}`} onClick={() => open({ kind: "additionalUrl", index })}>
              <span className="truncate">{url}</span>
              <ArrowUpRight />
            </button>
          </FieldRow>
        ))}
      </div>
      <div className="vb-sect">
        <div className="vb-sect-head">
          Notes
          {entry.notes && (
            <button
              type="button"
              className={cn("btn ghost sm vb-sect-act", copied === "notes" && "is-copied")}
              aria-label="Copy notes"
              onClick={() => void onCopy({ kind: "notes" }, "Notes", "notes")}
            >
              <Copy /> {copied === "notes" ? "Copied" : "Copy"}
            </button>
          )}
        </div>
        {entry.notes ? (
          <div className="vb-notes">
            <Notes text={entry.notes} onOpen={(url) => open({ kind: "inNotes", url })} />
          </div>
        ) : (
          <div className="vb-notes empty">No notes.</div>
        )}
      </div>
      <div className="vb-sect">
        <div className="vb-sect-head">Details</div>
        <div className="vb-fields px-3.5 py-1">
          <Prop label="Group">
            <button
              type="button"
              className="vb-chip is-action"
              title="Show this Group's Entries"
              onClick={() => actions.leave(() => showView({ scope: { kind: "group", vault: entry.vault, group: entry.group }, entry: here }))}
            >
              <EntryGroupIcon entry={entry} />
              {entry.groupPath.length > 1 ? entry.groupPath[entry.groupPath.length - 1] : entry.vaultName}
            </button>
          </Prop>
          <Prop label="Tags">
            {entry.tags.map((tag) => (
              <span key={tag} className="tag vb-tag-chip">
                <button
                  type="button"
                  className="vb-tag-go"
                  title={`Show the Entries tagged ${tag}`}
                  onClick={() => actions.leave(() => showView({ scope: { kind: "tag", tag }, entry: here }))}
                >
                  <span className="dot" style={{ background: colorVar(colorOf(entry.vault, tag)) }} />
                  {tag}
                </button>
                <button type="button" className="vb-tag-x" aria-label={`Remove tag ${tag}`} title="Remove tag" onClick={() => void removeTag(tag)}>
                  <X />
                </button>
              </span>
            ))}
            <AddTag entry={entry} />
          </Prop>
          <Prop label="Colour">
            {entry.color ? (
              <span className="hstack gap-1.5">
                <span className="dot" style={{ background: colorVar(entry.color) }} />
                {COLOR_NAMES[entry.color]}
              </span>
            ) : (
              <span className="subtle">None</span>
            )}
          </Prop>
          <Prop label="Expires">
            {expiry.kind === "never" && <span className="subtle">Never</span>}
            {expiry.kind === "expired" && (
              <>
                <Badge tone="danger">Expired</Badge>
                <span className="subtle">{expiry.date}</span>
              </>
            )}
            {expiry.kind === "soon" && (
              <>
                <Badge tone="warn">{expiry.days === 0 ? "Today" : `In ${expiry.days} day${expiry.days === 1 ? "" : "s"}`}</Badge>
                <span className="subtle">{expiry.date}</span>
              </>
            )}
            {expiry.kind === "later" && expiry.date}
          </Prop>
          <Prop label="Strength">
            {entry.strength ? <StrengthMeter strength={entry.strength} className="vb-strength" /> : <span className="subtle">No password</span>}
          </Prop>
          <Prop label="Modified">{entry.modified !== null ? <time title={formatDateTime(entry.modified)}>{formatDate(entry.modified)}</time> : <span className="subtle">Unknown</span>}</Prop>
          <Prop label="Created">{entry.created !== null ? <time title={formatDateTime(entry.created)}>{formatDate(entry.created)}</time> : <span className="subtle">Unknown</span>}</Prop>
        </div>
      </div>
    </>
  );
}

/** The `+` after the tags: a small field that adds what is typed to the Entry's tags on Enter,
 * without opening the editor. Commas separate several. */
function AddTag({ entry }: { entry: Entry }) {
  const [adding, setAdding] = useState(false);
  const [text, setText] = useState("");
  // Enter closes the field, which may blur it too: the tags are added once.
  const open = useRef(false);
  open.current = adding;
  const close = () => {
    open.current = false;
    setAdding(false);
    setText("");
  };
  const add = async () => {
    const typed = text.trim();
    if (!open.current) return;
    close();
    if (!typed) return;
    try {
      await api.addTags(entry.vault, entry.id, typed);
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  if (!adding) {
    return (
      <button type="button" className="btn ghost sm icon vb-tag-add" aria-label="Add tag" title="Add tag" onClick={() => setAdding(true)}>
        <Plus />
      </button>
    );
  }
  return (
    <label className="input vb-tag-input">
      <input
        autoFocus
        aria-label="New tag"
        placeholder="Tag"
        value={text}
        spellCheck={false}
        autoComplete="off"
        onChange={(event) => setText(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            void add();
          } else if (event.key === "Escape") {
            event.preventDefault();
            close();
          }
        }}
        onBlur={() => void add()}
      />
    </label>
  );
}

/** The icon of the Group the Entry is in. */
function EntryGroupIcon({ entry }: { entry: Entry }) {
  const groups = useGroups(entry.vault).data;
  const group = groups ? findGroup(groups, (group) => group.id === entry.group) : null;
  return group ? <GroupIcon icon={group.icon} /> : <Folder />;
}

function Prop({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="vb-prop">
      <span className="k">{label}</span>
      <span className="v">{children}</span>
    </div>
  );
}

function SectionHead({ title, count, children }: { title: string; count: number; children?: ReactNode }) {
  return (
    <div className="vb-sect-head">
      {title} <span className="count">{count}</span>
      {children}
    </div>
  );
}

/** The custom fields the Fields tab lists, by their index in the Entry: those TOTP settings are
 * kept in are the TOTP tile's while the Entry has TOTP. */
function shownCustomFields(entry: Entry) {
  return entry.customFields.flatMap((field, index) => (entry.totp && field.totpStorage ? [] : [{ field, index }]));
}

function Fields({ entry, copied, onCopy }: { entry: Entry; copied: string | null; onCopy: CopyHandler }) {
  // By field name: a Merge that adds or reorders fields doesn't reveal another one.
  const [revealed, setRevealed] = useState<Record<string, string>>({});
  useEffect(() => {
    const hide = () => setRevealed({});
    window.addEventListener("blur", hide);
    return () => window.removeEventListener("blur", hide);
  }, []);
  const toggle = async (name: string) => {
    if (name in revealed) {
      const next = { ...revealed };
      delete next[name];
      return setRevealed(next);
    }
    try {
      const value = await api.revealCustomField(entry.vault, entry.id, name);
      setRevealed((current) => ({ ...current, [name]: value }));
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  const fields = shownCustomFields(entry);
  return (
    <>
      <SectionHead title="Custom fields" count={fields.length} />
      {fields.length === 0 ? (
        <div className="vb-notes empty">No custom fields.</div>
      ) : (
        <div className="vb-fields">
          {fields.map(({ field, index }) => {
            const value = field.value ?? revealed[field.name];
            const key = `field:${index}`;
            return (
              <FieldRow
                key={index}
                label={field.name}
                copied={copied === key}
                onCopy={field.isEmpty ? undefined : () => void onCopy({ kind: "customField", name: field.name }, field.name, key)}
                actions={
                  field.protected &&
                  !field.isEmpty && (
                    <button type="button" className="btn ghost sm icon" aria-label={field.name in revealed ? "Hide" : "Show"} title={field.name in revealed ? "Hide" : "Show"} onClick={() => void toggle(field.name)}>
                      {field.name in revealed ? <EyeOff /> : <Eye />}
                    </button>
                  )
                }
              >
                {field.isEmpty ? (
                  <span className="subtle">Empty</span>
                ) : value === undefined ? (
                  <span className="val vb-pw masked">{MASK.slice(0, 10)}</span>
                ) : (
                  <span className={cn("val selectable", field.protected && "vb-pw")}>{value}</span>
                )}
              </FieldRow>
            );
          })}
        </div>
      )}
    </>
  );
}

function Files({ entry }: { entry: Entry }) {
  const { actions } = useShell();
  const save = async (index: number) => {
    try {
      const path = await api.saveAttachment(entry.vault, entry.id, index);
      if (path) toast(`Saved to ${path}`);
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  return (
    <>
      <SectionHead title="Attachments" count={entry.attachments.length} />
      {entry.attachments.length === 0 ? (
        <div className="vb-notes empty">No attachments.</div>
      ) : (
        <div className="vb-fields">
          {entry.attachments.map((attachment) => (
            <div key={attachment.index} className="vb-file">
              <span className="vb-file-ico">{attachment.preview === "text" ? <FileText /> : <FileKey />}</span>
              <div className="vstack min-w-0 flex-1 gap-0">
                <span className="name truncate">{attachment.name}</span>
                <span className="size">{formatSize(attachment.size)}</span>
              </div>
              {attachment.preview !== "none" && (
                <Button
                  variant="ghost"
                  size="sm"
                  onClick={() =>
                    actions.openOverlay({ kind: "attachment", vault: entry.vault, entry: entry.id, index: attachment.index, name: attachment.name })
                  }
                >
                  Preview
                </Button>
              )}
              <Button variant="ghost" size="sm" onClick={() => void save(attachment.index)}>
                Save…
              </Button>
            </div>
          ))}
        </div>
      )}
    </>
  );
}

function Access({ entry }: { entry: Entry }) {
  const forget = async (host: string | null) => {
    try {
      await api.forgetAccess(entry.vault, entry.id, host);
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  const remembered = entry.rememberedAccess;
  return (
    <>
      <SectionHead title="Browser access" count={remembered.length}>
        {remembered.length > 0 && (
          <Button variant="ghost" size="sm" onClick={() => void forget(null)}>
            Forget all
          </Button>
        )}
      </SectionHead>
      {remembered.length === 0 ? (
        <div className="vb-notes empty">No site has asked for this Entry yet. Access decisions you remember show here.</div>
      ) : (
        <div className="vb-fields">
          {remembered.map((access) => (
            <div key={access.host} className="vb-acc">
              <Globe />
              <span className="host truncate">{access.host}</span>
              <Badge tone={access.allowed ? "ok" : "danger"}>{access.allowed ? "Allowed" : "Denied"}</Badge>
              <Button variant="ghost" size="sm" onClick={() => void forget(access.host)}>
                Forget
              </Button>
            </div>
          ))}
        </div>
      )}
      <p className="hint mt-3">An Access decision overrides the Vault's Default access policy for that site.</p>
    </>
  );
}
