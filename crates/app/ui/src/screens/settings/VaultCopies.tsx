// Vault settings C's copies of a Vault, next to "Merge another Vault file…": rows in the General
// section that open inline cards, as the Merge card does (`MergeVaultFile.tsx`).
//
// - "Save an encrypted copy…" writes a Vault file with this Vault's Master key, of the whole
//   Vault or of one Group (`save_vault_copy`). The Vault keeps its own Vault file.
// - "Export unencrypted…" writes a CSV in Bitwarden's layout, or a printable emergency sheet
//   (HTML), only once the user has ticked that they understand it holds every password in the
//   clear (`export_vault`, ADR 0004).
//
// Each copy is the Vault as it is in memory now, unsaved changes included, which the cards say.
// The user picks the file in a dialog Rust shows (`choose_vault_copy_file`), and Rust writes the
// copy itself, so no password reaches the web UI (ADR 0008).

import { useRef, useState } from "react";
import { CircleAlert, FileDown, Info, LoaderCircle, ShieldAlert, X } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { GroupId, UnencryptedFormat, VaultId } from "@/bindings";
import { useGroups } from "@/api/queries";
import { Button, Segmented, Switch } from "@/kit";
import "@/screens/vault-key/vault-key.css";

import { GroupPicker, groupChoices } from "./GroupPicker";
import { SettingRow } from "./SettingsLayout";

/** The search's words for the rows. */
export const BACKUP_SEARCH = "Save an encrypted copy backup kdbx duplicate group archive";
export const EXPORT_SEARCH = "Export unencrypted CSV Bitwarden emergency sheet print paper plain text";

const BACKUP_NOTE = "A Vault file that opens with this Vault's Master key, of the whole Vault or of one Group. This Vault keeps its own Vault file.";
const EXPORT_NOTE = "A CSV for another password manager, or a sheet to print. Every password in it is readable by anyone who gets the file.";

/** Said in both cards: what goes in a copy. */
export const AS_IT_IS_NOW = "The copy is this Vault as it is now, unsaved changes included.";

/** The warning the user must accept before an unencrypted export. */
export const UNENCRYPTED_WARNING =
  "This file isn't encrypted. Anyone or anything that can read it, such as another program, a sync service or a backup, can read every password in it.";
export const UNDERSTOOD = "I understand that this file holds every password unencrypted";

/** The file's name, without its folders. */
const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

/** Escape closes a card, not the page around it. */
function closeOnEscape(busy: boolean, onClose: () => void) {
  return (event: React.KeyboardEvent) => {
    if (event.key === "Escape" && !busy) {
      event.preventDefault();
      event.stopPropagation();
      onClose();
    }
  };
}

function CardHead({ icon, label, desc, busy, onClose }: { icon: React.ReactNode; label: string; desc: string; busy: boolean; onClose: () => void }) {
  return (
    <div className="set-row kc-head">
      <span className="tile">{icon}</span>
      <div className="txt">
        <div className="lbl">{label}</div>
        <div className="desc">{desc}</div>
      </div>
      <div className="ctl">
        <button type="button" className="btn sm ghost icon" aria-label="Close" title="Close (Esc)" disabled={busy} onClick={onClose}>
          <X />
        </button>
      </div>
    </div>
  );
}

/** What a card says once its copy is written. */
function Written({ head, title, path, note, onClose, again }: { head: React.ReactNode; title: string; path: string; note: string; onClose: () => void; again: () => void }) {
  return (
    <section className="kc" aria-label={title} onKeyDown={closeOnEscape(false, onClose)}>
      {head}
      <div className="set-row" role="status">
        <div className="txt">
          <div className="lbl">
            {title} to “{fileName(path)}”
          </div>
          <div className="desc">
            <span className="kfile-name" title={path}>
              <span className="truncate">{path}</span>
            </span>
          </div>
        </div>
      </div>
      <div className="kc-foot">
        <span className="hint">
          <Info className="ico-sm" /> {note}
        </span>
        <span className="spacer" />
        <Button variant="ghost" size="sm" onClick={again}>
          Another…
        </Button>
        <Button variant="primary" size="sm" autoFocus onClick={onClose}>
          Done
        </Button>
      </div>
    </section>
  );
}

/** The row with "Save copy…", or the card that saves an encrypted copy. */
export function BackupVaultSection({ vault, name, open, onOpen, onClose }: { vault: VaultId; name: string; open: boolean; onOpen: () => void; onClose: () => void }) {
  if (open) {
    return (
      <div className="vk">
        <BackupVaultCard key={vault} vault={vault} name={name} onClose={onClose} />
      </div>
    );
  }
  return (
    <SettingRow label="Save an encrypted copy" desc={BACKUP_NOTE}>
      <Button size="sm" onClick={onOpen}>
        <FileDown /> Save copy…
      </Button>
    </SettingRow>
  );
}

export function BackupVaultCard({ vault, name, onClose }: { vault: VaultId; name: string; onClose: () => void }) {
  const groups = useGroups(vault).data;
  const [oneGroup, setOneGroup] = useState(false);
  const [group, setGroup] = useState<GroupId | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [written, setWritten] = useState<string | null>(null);

  const choices = groups ? groupChoices(groups) : [];
  const groupName = choices.find((choice) => choice.group.id === group)?.group.name ?? null;
  const scope = oneGroup ? group : null;
  const ready = !oneGroup || group !== null;

  const save = async () => {
    if (busy || !ready) return;
    setError(null);
    try {
      const path = await api.chooseVaultCopyFile(vault, "kdbx", scope);
      if (!path) return;
      setBusy(true);
      await api.saveVaultCopy(vault, path, scope);
      setWritten(path);
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  };

  const head = (
    <CardHead
      icon={<FileDown />}
      label={`Save an encrypted copy of “${name}”`}
      desc="The copy opens with this Vault's Master key, in keefast or any KeePass app."
      busy={busy}
      onClose={onClose}
    />
  );

  if (written) {
    return (
      <Written
        head={head}
        title={oneGroup && groupName ? `Saved a copy of “${groupName}”` : "Saved an encrypted copy"}
        path={written}
        note="This Vault still saves to its own Vault file."
        onClose={onClose}
        again={() => setWritten(null)}
      />
    );
  }

  return (
    <form
      className="kc"
      aria-label={`Save an encrypted copy of ${name}`}
      onSubmit={(event) => {
        event.preventDefault();
        void save();
      }}
      onKeyDown={closeOnEscape(busy, onClose)}
    >
      {head}
      <div className="set-row">
        <div className="txt">
          <div className="lbl">Only one Group</div>
          <div className="desc">That Group and its subgroups, with their Entries' history and attachments. Nothing else of the Vault, and no Recycle Bin.</div>
        </div>
        <div className="ctl">
          <Switch checked={oneGroup} onCheckedChange={setOneGroup} label="Only one Group" disabled={busy} />
        </div>
      </div>
      {oneGroup && (
        <div className="set-row">
          <div className="txt">
            <div className="lbl">Group</div>
          </div>
          <div className="ctl">
            <GroupPicker
              vault={vault}
              label="Group to copy"
              value={group}
              valueName={groupName}
              placeholder="Choose a Group"
              menuLabel="Copy this Group"
              binNote="The Recycle Bin isn't copied"
              onPick={setGroup}
            />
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
            <Info className="ico-sm" /> {AS_IT_IS_NOW}
          </span>
        )}
        <span className="spacer" />
        <Button variant="ghost" size="sm" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" size="sm" disabled={busy || !ready}>
          {busy ? (
            <>
              <LoaderCircle className="vb-spin" /> Saving…
            </>
          ) : (
            "Save copy…"
          )}
        </Button>
      </div>
    </form>
  );
}

const FORMATS = [
  { value: "csv", label: "CSV" },
  { value: "emergencySheet", label: "Emergency sheet" },
] as const satisfies readonly { value: UnencryptedFormat; label: string }[];

const FORMAT_NOTES: Record<UnencryptedFormat, string> = {
  csv: "In Bitwarden's CSV layout, with each Entry's Group as its folder. Bitwarden, keefast and most password managers import it. A custom field whose value runs over several lines goes in the notes.",
  emergencySheet: "A page to print and keep somewhere safe: each Entry's title, username, password, website, TOTP secret and notes, by Group.",
};

/** The row with "Export…", or the card that exports. */
export function ExportVaultSection({ vault, name, open, onOpen, onClose }: { vault: VaultId; name: string; open: boolean; onOpen: () => void; onClose: () => void }) {
  if (open) {
    return (
      <div className="vk">
        <ExportVaultCard key={vault} vault={vault} name={name} onClose={onClose} />
      </div>
    );
  }
  return (
    <SettingRow label="Export unencrypted" desc={EXPORT_NOTE}>
      <Button size="sm" onClick={onOpen}>
        <ShieldAlert /> Export…
      </Button>
    </SettingRow>
  );
}

export function ExportVaultCard({ vault, name, onClose }: { vault: VaultId; name: string; onClose: () => void }) {
  const [format, setFormat] = useState<UnencryptedFormat>("csv");
  const [understood, setUnderstood] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [written, setWritten] = useState<{ path: string; format: UnencryptedFormat } | null>(null);
  const checkRef = useRef<HTMLInputElement>(null);

  const exportIt = async () => {
    if (busy) return;
    if (!understood) {
      checkRef.current?.focus();
      return;
    }
    setError(null);
    try {
      const path = await api.chooseVaultCopyFile(vault, format, null);
      if (!path) return;
      setBusy(true);
      await api.exportVault(vault, path, format);
      setWritten({ path, format });
      // Asked again for the next file.
      setUnderstood(false);
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setBusy(false);
    }
  };

  const head = (
    <CardHead
      icon={<ShieldAlert />}
      label={`Export “${name}” unencrypted`}
      desc="Entries outside the Recycle Bin, without their history or attachments."
      busy={busy}
      onClose={onClose}
    />
  );

  if (written) {
    return (
      <Written
        head={head}
        title={written.format === "csv" ? "Exported a CSV" : "Saved an emergency sheet"}
        path={written.path}
        note={written.format === "csv" ? "Delete the file once it is imported." : "Delete the file once it is printed."}
        onClose={onClose}
        again={() => setWritten(null)}
      />
    );
  }

  return (
    <form
      className="kc"
      aria-label={`Export ${name} unencrypted`}
      onSubmit={(event) => {
        event.preventDefault();
        void exportIt();
      }}
      onKeyDown={closeOnEscape(busy, onClose)}
    >
      {head}
      <div className="set-row">
        <div className="txt">
          <div className="lbl">Format</div>
          <div className="desc">{FORMAT_NOTES[format]}</div>
        </div>
        <div className="ctl">
          <Segmented label="Format" value={format} options={FORMATS} onValueChange={setFormat} />
        </div>
      </div>
      <div className="set-note danger" role="note">
        <ShieldAlert />
        <div>
          <p>{UNENCRYPTED_WARNING}</p>
          <label className="export-ack">
            <input ref={checkRef} type="checkbox" checked={understood} disabled={busy} onChange={(event) => setUnderstood(event.target.checked)} />
            <span>{UNDERSTOOD}</span>
          </label>
        </div>
      </div>
      <div className="kc-foot">
        {error ? (
          <span className="error-msg" role="alert">
            <CircleAlert /> {error}
          </span>
        ) : (
          <span className="hint">
            <Info className="ico-sm" /> {AS_IT_IS_NOW}
          </span>
        )}
        <span className="spacer" />
        <Button variant="ghost" size="sm" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
        <Button type="submit" variant="danger" size="sm" disabled={busy || !understood}>
          {busy ? (
            <>
              <LoaderCircle className="vb-spin" /> Exporting…
            </>
          ) : (
            "Export…"
          )}
        </Button>
      </div>
    </form>
  );
}
