// Vault settings C's "Import credentials…": a row in the General section, beside "Merge another
// Vault file…", that opens an inline card as that one does (`MergeVaultFile.tsx`). The user says
// what made the file (keefast doesn't guess) and picks it in a dialog Rust shows
// (`choose_file_to_import`); Rust reads it and says what it would add (`preview_import`): a count,
// the first titles, the Groups, and how many rows can't be read. Passwords, TOTP secrets and
// notes never reach the UI (ADR 0004). The Entries go into a Group the user picks, or a new Group
// made in it, as one unsaved change to the Vault (`import_credentials`), which the card can undo
// by deleting the Entries it added, then the Groups it made that nothing else has been put in
// since. Vault settings opened at the "import" section, as the palette's "Import credentials…"
// does, open the card at once.

import { useEffect, useRef, useState } from "react";
import { CircleAlert, FileInput, Info, LoaderCircle, Undo2, X } from "lucide-react";

import { api, errorMessage } from "@/api";
import { useGroups } from "@/api/queries";
import type { CredentialsImported, ImportFormat, ImportPreview, ImportTarget, VaultId } from "@/bindings";
import { Button, Kbd, Select, Switch } from "@/kit";
import { useShortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { entriesCount } from "@/screens/dialogs/DeleteDialog";
import { findGroup } from "@/screens/dialogs/logic";
import "@/screens/vault-key/vault-key.css";

import { GroupPicker, groupChoices } from "./GroupPicker";
import { SettingRow } from "./SettingsLayout";

/** The search's words for the row. */
export const IMPORT_SEARCH =
  "Import credentials passwords logins migrate move from browser Chrome Edge Firefox Safari Bitwarden 1Password 1pux KeePass KeePassXC XML CSV JSON";

const IMPORT_NOTE = "Bring in passwords exported from a browser, Bitwarden, 1Password or KeePass.";

/** What can make a file to import, in the order the menu lists them. */
export const FORMATS: readonly { value: ImportFormat; label: string; source: string }[] = [
  { value: "browserCsv", label: "Chrome, Edge, Firefox or Safari (CSV)", source: "the browser" },
  { value: "bitwardenJson", label: "Bitwarden (JSON)", source: "Bitwarden" },
  { value: "bitwardenCsv", label: "Bitwarden (CSV)", source: "Bitwarden" },
  { value: "onePux", label: "1Password (1PUX)", source: "1Password" },
  { value: "onePasswordCsv", label: "1Password (CSV)", source: "1Password" },
  { value: "keepassXml", label: "KeePass or KeePassXC (XML)", source: "KeePass" },
];

const source = (format: ImportFormat) => FORMATS.find((f) => f.value === format)?.source ?? "another app";

/** The name a new Group gets unless the user types another. */
export const newGroupName = (format: ImportFormat) => `Imported from ${source(format).replace(/^the /, "")}`;

/** What can't be read in a file, before the import or after it: a CSV file's rows, the others'
 * items. */
const unreadable = (format: ImportFormat, count: number, imported = false) => {
  const unit = format.endsWith("Csv") ? "row" : "item";
  const what = count === 1 ? `1 ${unit}` : `${count} ${unit}s`;
  if (!imported) return `${what} can't be read and will be skipped.`;
  return `${what} couldn't be read and ${count === 1 ? "was" : "were"} skipped.`;
};

/** The file's name, without its folders. */
const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

/** The row with "Import…", or the card that imports. */
export function ImportCredentialsSection({
  vault,
  name,
  open,
  onOpen,
  onClose,
}: {
  vault: VaultId;
  name: string;
  open: boolean;
  onOpen: () => void;
  onClose: () => void;
}) {
  if (open) {
    // The card's styles are the change-key card's, scoped under `.vk`.
    return (
      <div className="vk">
        <ImportCredentialsCard key={vault} vault={vault} name={name} onClose={onClose} />
      </div>
    );
  }
  return (
    <SettingRow label="Import credentials" desc={IMPORT_NOTE}>
      <Button size="sm" onClick={onOpen}>
        <FileInput /> Import…
      </Button>
    </SettingRow>
  );
}

type Done = { file: string; into: string; result: CredentialsImported };

export function ImportCredentialsCard({ vault, name, onClose }: { vault: VaultId; name: string; onClose: () => void }) {
  const groups = useGroups(vault).data;
  const [format, setFormat] = useState<ImportFormat>("browserCsv");
  const [path, setPath] = useState<string | null>(null);
  const [picked, setPicked] = useState<string | null>(null);
  const [inNewGroup, setInNewGroup] = useState(true);
  // Follows the format until the user types a name of their own.
  const [groupName, setGroupName] = useState<string | null>(null);
  const [preview, setPreview] = useState<ImportPreview | null>(null);
  const [previewing, setPreviewing] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [done, setDone] = useState<Done | null>(null);
  const [undone, setUndone] = useState(false);

  const into = picked ?? groups?.id ?? null;
  const intoName = groups ? (groupChoices(groups).find(({ group }) => group.id === into)?.group.name ?? null) : null;
  const newName = (groupName ?? newGroupName(format)).trim();

  // What the file would add, read again whenever the file or its format changes. An answer for a
  // file or format no longer chosen is dropped.
  const asked = useRef(0);
  useEffect(() => {
    const ask = ++asked.current;
    setPreview(null);
    if (!path) return;
    setPreviewing(true);
    setError(null);
    api
      .previewImport(path, format)
      .then((answer) => ask === asked.current && setPreview(answer))
      .catch((failure) => ask === asked.current && setError(errorMessage(failure)))
      .finally(() => ask === asked.current && setPreviewing(false));
  }, [path, format]);

  const choose = async () => {
    try {
      const chosen = await api.chooseFileToImport(format);
      if (chosen) setPath(chosen);
    } catch (failure) {
      setError(errorMessage(failure));
    }
  };

  const ready = !!path && !!preview && preview.entries > 0 && into !== null && (!inNewGroup || newName !== "");

  const runImport = async () => {
    if (busy || done || !ready || !path || into === null) return;
    setBusy(true);
    setError(null);
    const target: ImportTarget = inNewGroup ? { kind: "newGroup", parent: into, name: newName } : { kind: "group", group: into };
    try {
      const result = await api.importCredentials(vault, path, format, target);
      setDone({ file: path, into: inNewGroup ? newName : (intoName ?? name), result });
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  };

  // Deleting what the import added undoes it: its Entries, then each Group it made that holds no
  // Entry now. One the user has put an Entry in since is kept, with that Entry: deleting a
  // Group deletes what is in it, for good when the Vault has no Recycle Bin.
  const undo = async () => {
    if (!done || busy) return;
    setBusy(true);
    setError(null);
    try {
      const { entries, groups: made } = done.result;
      if (entries.length > 0) await api.deleteEntries(entries.map((entry) => ({ vault, entry })));
      if (made.length > 0) {
        const tree = await api.listGroups(vault);
        for (const group of made) {
          if (findGroup(tree, group)?.totalEntries === 0) await api.deleteGroup(vault, group);
        }
      }
      setUndone(true);
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  };

  const again = () => {
    setDone(null);
    setUndone(false);
    setPath(null);
    setError(null);
  };

  // Only from inside this card: Vault settings can show other cards that take Ctrl Enter too.
  const formRef = useRef<HTMLFormElement>(null);
  useShortcut("Ctrl Enter", () => void runImport(), { when: (event) => event.target instanceof Node && !!formRef.current?.contains(event.target) });

  const head = (
    <div className="set-row kc-head">
      <span className="tile">
        <FileInput />
      </span>
      <div className="txt">
        <div className="lbl">Import credentials into “{name}”</div>
        <div className="desc">keefast reads the file on this computer and shows you what it will add before anything is written.</div>
      </div>
      <div className="ctl">
        <button type="button" className="btn sm ghost icon" aria-label="Close" title="Close (Esc)" disabled={busy} onClick={onClose}>
          <X />
        </button>
      </div>
    </div>
  );

  const escape = (event: React.KeyboardEvent) => {
    // Escape closes the card, not the page around it.
    if (event.key === "Escape" && !busy) {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    }
  };

  if (done) {
    const added = done.result.entries.length;
    const skipped = done.result.skipped;
    return (
      <section className="kc" aria-label={`Imported into ${name}`} onKeyDown={escape}>
        {head}
        <div className="set-row" role="status">
          <div className="txt">
            <div className="lbl">
              {undone ? `Undid the import of “${fileName(done.file)}”` : `Imported ${entriesCount(added)} into “${done.into}”`}
            </div>
            <div className="desc">
              {undone
                ? "What it added is in the Recycle Bin, or deleted when the Vault has none."
                : skipped > 0
                  ? unreadable(format, skipped, true)
                  : `Everything in “${fileName(done.file)}” was imported.`}
            </div>
          </div>
        </div>
        <div className="kc-foot">
          {error ? (
            <span className="error-msg" role="alert">
              <CircleAlert /> {error}
            </span>
          ) : (
            <span className="hint">
              <Info className="ico-sm" /> {undone ? "Undoing is a change to this Vault too." : "The import is a change to this Vault, saved as any other."}
            </span>
          )}
          <span className="spacer" />
          {!undone && (
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => void undo()}>
              <Undo2 /> Undo
            </Button>
          )}
          <Button variant="ghost" size="sm" disabled={busy} onClick={again}>
            Import another…
          </Button>
          <Button variant="primary" size="sm" autoFocus onClick={onClose}>
            Done
          </Button>
        </div>
      </section>
    );
  }

  return (
    <form
      ref={formRef}
      className="kc"
      aria-label={`Import credentials into ${name}`}
      onSubmit={(event) => {
        event.preventDefault();
        void runImport();
      }}
      onKeyDown={escape}
    >
      {head}
      <div className="set-row">
        <div className="txt">
          <div className="lbl">Exported from</div>
          <div className="desc">Export your passwords there first, unencrypted, then choose the file here.</div>
        </div>
        <div className="ctl">
          <Select label="Exported from" value={format} onValueChange={setFormat} options={FORMATS} className="w-[260px]" />
        </div>
      </div>
      <div className="set-row">
        <div className="txt">
          <div className="lbl">File</div>
          <div className="desc">
            <span className={cn("kfile-name", !path && "none")} title={path ?? undefined}>
              <span className="truncate">{path ?? "None chosen"}</span>
            </span>
          </div>
        </div>
        <div className="ctl">
          <Button size="sm" disabled={busy} onClick={() => void choose()}>
            Choose…
          </Button>
        </div>
      </div>
      <div className="set-row">
        <div className="txt">
          <div className="lbl">Into</div>
          <div className="desc">{inNewGroup ? "The new Group is made in this Group." : "Folders in the file become Groups in this Group."}</div>
        </div>
        <div className="ctl">
          <GroupPicker
            vault={vault}
            label="Import into"
            value={into}
            valueName={intoName}
            placeholder="Choose a Group"
            menuLabel="Import into"
            binNote="Nothing is imported into the Recycle Bin."
            onPick={setPicked}
          />
        </div>
      </div>
      <div className="set-row">
        <div className="txt">
          <div className="lbl">In a new Group</div>
          <div className="desc">Keeps what you import together, and easy to undo.</div>
        </div>
        <div className="ctl">
          {inNewGroup && (
            <div className="input">
              <input aria-label="New Group's name" value={groupName ?? newGroupName(format)} disabled={busy} onChange={(event) => setGroupName(event.target.value)} />
            </div>
          )}
          <Switch checked={inNewGroup} onCheckedChange={setInNewGroup} label="In a new Group" disabled={busy} />
        </div>
      </div>
      {(previewing || preview) && (
        <div className="set-row" role="status" aria-label="What the import will add">
          <div className="txt">
            {previewing || !preview ? (
              <div className="lbl">
                <LoaderCircle className="vb-spin ico-sm" /> Reading “{path ? fileName(path) : ""}”…
              </div>
            ) : (
              <>
                <div className="lbl">{preview.entries > 0 ? `${entriesCount(preview.entries)} will be added` : "This file holds no credentials to import"}</div>
                <div className="desc">
                  {preview.titles.length > 0 && (
                    <div>
                      {preview.titles.join(", ")}
                      {preview.entries > preview.titles.length && ` and ${preview.entries - preview.titles.length} more`}
                    </div>
                  )}
                  {preview.groups.length > 0 && (
                    <div>
                      In Groups {preview.groups.map((group) => `“${group}”`).join(", ")}
                      {preview.moreGroups > 0 && ` and ${preview.moreGroups} more`}
                    </div>
                  )}
                  {preview.skipped > 0 && (
                    <div className="import-skipped">
                      <CircleAlert className="ico-sm" /> {unreadable(format, preview.skipped)}
                    </div>
                  )}
                </div>
              </>
            )}
          </div>
        </div>
      )}
      <div className="kc-foot">
        {error ? (
          <span className="error-msg" role="alert">
            <CircleAlert /> {error}
          </span>
        ) : (
          <span className="hint">
            <Info className="ico-sm" /> The file is only read. The import is a change to this Vault, saved as any other.
          </span>
        )}
        <span className="spacer" />
        <Button variant="ghost" size="sm" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" size="sm" disabled={busy || !ready}>
          {busy ? (
            <>
              <LoaderCircle className="vb-spin" /> Importing…
            </>
          ) : (
            <>
              {preview && preview.entries > 0 ? `Import ${entriesCount(preview.entries)}` : "Import"} <Kbd combo="Ctrl Enter" />
            </>
          )}
        </Button>
      </div>
    </form>
  );
}
