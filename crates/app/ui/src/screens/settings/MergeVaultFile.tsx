// Vault settings C's "Merge another Vault file…": a row in the General section that opens an
// inline card, as the Security section's change-key card does (`VaultKeySection.tsx`). The user
// picks a Vault file in a dialog Rust shows (`choose_vault_file_to_merge`; ADR 0008 keeps the
// file's contents in Rust), and gives its Master key if it isn't the open Vault's. keefast
// Merges it as a sync does (`merge_vault_file`, ADR 0002) and the card then says what the Merge
// changed. Unlocking the other file runs its key derivation, which can take seconds: the card
// shows "Merging…" meanwhile, as unlocking shows "Unlocking…". The Merge is an unsaved change to
// the Vault; the other file is only read. Vault settings opened at the "merge" section, as the
// palette's "Merge another Vault file…" does, open the card at once.

import { useEffect, useRef, useState } from "react";
import { CircleAlert, Eye, EyeOff, FileKey2, GitMerge, Info, LoaderCircle, X } from "lucide-react";

import { ApiError, api, errorMessage } from "@/api";
import type { VaultFileMerged, VaultId } from "@/bindings";
import { Button, CapsLockHint, Kbd, Switch, useRevealed } from "@/kit";
import { useShortcut } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import "@/screens/vault-key/vault-key.css";

import { SettingRow } from "./SettingsLayout";

/** The search's words for the row. */
export const MERGE_SEARCH = "Merge another Vault file kdbx backup copy import combine bring in sync";

const MERGE_NOTE = "Bring in what another Vault file holds, such as a backup or a copy kept on another device. That file stays as it is.";

/** Said when the open Vault's Master key doesn't open the file and the user gave no other. */
export const OTHER_KEY = "This Vault file has another Master key. Type it to Merge.";

/** The row with "Merge…", or the card that Merges. */
export function MergeVaultFileSection({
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
        <MergeVaultFileCard key={vault} vault={vault} name={name} onClose={onClose} />
      </div>
    );
  }
  return (
    <SettingRow label="Merge another Vault file" desc={MERGE_NOTE}>
      <Button size="sm" onClick={onOpen}>
        <GitMerge /> Merge…
      </Button>
    </SettingRow>
  );
}

/** The file's name, without its folders. */
const fileName = (path: string) => path.split(/[\\/]/).pop() || path;

export function MergeVaultFileCard({ vault, name, onClose }: { vault: VaultId; name: string; onClose: () => void }) {
  const [path, setPath] = useState<string | null>(null);
  const [otherKey, setOtherKey] = useState(false);
  const [password, setPassword] = useState("");
  const [keyFile, setKeyFile] = useState<string | null>(null);
  const [shown, setShown] = useRevealed();
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [merged, setMerged] = useState<{ file: string; result: VaultFileMerged } | null>(null);
  const passwordRef = useRef<HTMLInputElement>(null);
  // Goes up when the key is asked for, to focus the password again.
  const [askKey, setAskKey] = useState(0);

  useEffect(() => {
    if (otherKey) passwordRef.current?.focus();
  }, [otherKey, askKey]);

  const choose = async () => {
    try {
      const picked = await api.chooseVaultFileToMerge();
      if (picked) {
        setPath(picked);
        setError(null);
      }
    } catch (failure) {
      setError(errorMessage(failure));
    }
  };

  const chooseKeyFile = async () => {
    try {
      const picked = await api.chooseKeyFile();
      if (picked) setKeyFile(picked);
    } catch (failure) {
      setError(errorMessage(failure));
    }
  };

  const merge = async () => {
    if (busy || merged) return;
    if (!path) {
      setError("Choose a Vault file to Merge.");
      return;
    }
    setBusy(true);
    setError(null);
    try {
      const result = await api.mergeVaultFile(vault, path, otherKey ? { password, keyFile } : null);
      // The other file's Master key is only needed to read it (ADR 0004).
      setPassword("");
      setMerged({ file: path, result });
    } catch (failure) {
      const apiError = failure instanceof ApiError ? failure : null;
      if (apiError?.kind === "wrongKey" && !otherKey) {
        setOtherKey(true);
        setError(OTHER_KEY);
      } else {
        setError(errorMessage(failure));
      }
      if (apiError?.kind === "wrongKey") setAskKey((count) => count + 1);
    } finally {
      setBusy(false);
    }
  };

  const again = () => {
    setMerged(null);
    setPath(null);
    setOtherKey(false);
    setKeyFile(null);
    setError(null);
  };

  // Only from inside this card: Vault settings can show the Merge and change-key cards at once,
  // and each takes Ctrl Enter.
  const formRef = useRef<HTMLFormElement>(null);
  useShortcut("Ctrl Enter", () => void merge(), { when: (event) => event.target instanceof Node && !!formRef.current?.contains(event.target) });

  const head = (
    <div className="set-row kc-head">
      <span className="tile">
        <GitMerge />
      </span>
      <div className="txt">
        <div className="lbl">Merge another Vault file into “{name}”</div>
        <div className="desc">Entries and Groups are matched up, and the newest version of each is kept: nothing is lost.</div>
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

  if (merged) {
    const { changes } = merged.result;
    return (
      <section className="kc" aria-label={`Merged into ${name}`} onKeyDown={escape}>
        {head}
        <div className="set-row" role="status">
          <div className="txt">
            <div className="lbl">
              {changes.length > 0 ? `Merged “${fileName(merged.file)}” into “${name}”` : `Nothing to Merge from “${fileName(merged.file)}”`}
            </div>
            <div className="desc">
              {changes.length > 0 ? (
                <ul className="merge-changes" aria-label="What the Merge changed">
                  {changes.map((change) => (
                    <li key={change}>{change}</li>
                  ))}
                </ul>
              ) : (
                `“${name}” already had everything that file holds.`
              )}
            </div>
          </div>
        </div>
        <div className="kc-foot">
          <span className="hint">
            <Info className="ico-sm" /> {changes.length > 0 ? "The Merge is a change to this Vault, saved as any other." : "Nothing changed."}
          </span>
          <span className="spacer" />
          <Button variant="ghost" size="sm" onClick={again}>
            Merge another…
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
      aria-label={`Merge another Vault file into ${name}`}
      onSubmit={(event) => {
        event.preventDefault();
        void merge();
      }}
      onKeyDown={escape}
    >
      {head}
      <div className="set-row">
        <div className="txt">
          <div className="lbl">Vault file</div>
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
          <div className="lbl">It has another Master key</div>
          <div className="desc">Leave this off when the file opens with this Vault's Master key.</div>
        </div>
        <div className="ctl">
          <Switch checked={otherKey} onCheckedChange={setOtherKey} label="It has another Master key" disabled={busy} />
        </div>
      </div>
      {otherKey && (
        <div data-part="key">
          <div className="set-row">
            <div className="txt">
              <label className="lbl" htmlFor="mv-password">
                Its master password
              </label>
            </div>
            <div className="ctl">
              <div className="input mono kin">
                <input
                  ref={passwordRef}
                  id="mv-password"
                  type={shown ? "text" : "password"}
                  value={password}
                  placeholder="The other file's master password"
                  spellCheck={false}
                  autoComplete="off"
                  disabled={busy}
                  onChange={(event) => setPassword(event.target.value)}
                />
                <button
                  type="button"
                  className="eye"
                  aria-label={shown ? "Hide the master password" : "Show the master password"}
                  title={shown ? "Hide password" : "Show password"}
                  onClick={() => setShown(!shown)}
                >
                  {shown ? <EyeOff className="ico-sm" /> : <Eye className="ico-sm" />}
                </button>
              </div>
              <CapsLockHint />
            </div>
          </div>
          <div className="set-row">
            <div className="txt">
              <div className="lbl">Its Key file</div>
              <div className="desc">
                <span className={cn("kfile-name", !keyFile && "none")} title={keyFile ?? undefined}>
                  <FileKey2 className="ico-sm" />
                  <span className="truncate">{keyFile ?? "None (optional)"}</span>
                </span>
              </div>
            </div>
            <div className="ctl">
              {keyFile && (
                <button type="button" className="btn sm ghost icon" aria-label="Remove the Key file" title="Remove the Key file" onClick={() => setKeyFile(null)}>
                  <X />
                </button>
              )}
              <Button size="sm" disabled={busy} onClick={() => void chooseKeyFile()}>
                Choose…
              </Button>
            </div>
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
            <Info className="ico-sm" /> That file is only read. The Merge is a change to this Vault, saved as any other.
          </span>
        )}
        <span className="spacer" />
        <Button variant="ghost" size="sm" disabled={busy} onClick={onClose}>
          Cancel
        </Button>
        <Button type="submit" variant="primary" size="sm" disabled={busy || !path}>
          {busy ? (
            <>
              <LoaderCircle className="vb-spin" /> Merging…
            </>
          ) : (
            <>
              Merge <Kbd combo="Ctrl Enter" />
            </>
          )}
        </Button>
      </div>
    </form>
  );
}
