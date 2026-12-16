// A locked Vault where its Entries would be: its master password and Key file, to unlock it
// in place (prototype "Locked Vault card"). It unlocks as Open a Vault's pane does
// (`useUnlockForm`): the Key file that last unlocked it offered again, a wrong key shaken and
// selected for the next try with why it failed, the key derivation's progress, and the master
// password shown on request and hidden again when the window loses the focus.

import { CircleAlert, Eye, EyeOff, FileKey, KeyRound, LoaderCircle, Lock, X } from "lucide-react";

import type { VaultSummary } from "@/bindings";
import { AffixInput, Badge, Button, CapsLockHint, Kbd, useRevealed } from "@/kit";
import { cn } from "@/lib/utils";
import { useUnlockForm } from "@/screens/open-vault/useUnlockForm";

export function LockedVault({ vault }: { vault: VaultSummary }) {
  const form = useUnlockForm(vault.location, vault.location.keyFile);
  const [shown, setShown] = useRevealed();
  const { busy, error, keyFile } = form;

  return (
    <div className="vb-locked">
      <form
        className="vb-ucard"
        onSubmit={(event) => {
          event.preventDefault();
          void form.unlock();
        }}
      >
        <div className="vb-ucard-head">
          <span className="vb-ucard-ico">
            <Lock />
          </span>
          <div>
            <h2>{vault.name}</h2>
            <div className="subtle mt-0.5">This Vault is locked.</div>
          </div>
          <span className="file">{vault.location.description}</span>
        </div>
        <div className="field">
          <label htmlFor="locked-password">Master password</label>
          <div key={form.shake} className={cn(form.shake > 0 && "vb-shake")}>
            <AffixInput
              ref={form.inputRef}
              id="locked-password"
              type={shown ? "text" : "password"}
              inputSize="lg"
              mono={shown}
              autoFocus
              autoComplete="off"
              spellCheck={false}
              invalid={error?.kind === "wrongKey"}
              leading={<KeyRound />}
              trailing={
                <button
                  type="button"
                  className="btn ghost sm icon"
                  aria-label={shown ? "Hide password" : "Show password"}
                  title={shown ? "Hide password" : "Show password"}
                  onClick={() => setShown(!shown)}
                >
                  {shown ? <EyeOff /> : <Eye />}
                </button>
              }
              placeholder="Type your master password"
              value={form.password}
              disabled={busy}
              onChange={(event) => form.setPassword(event.target.value)}
            />
          </div>
          <CapsLockHint />
          {error && !busy && (
            <span className="error-msg vb-unlock-error" role="alert">
              <CircleAlert className="ico-sm" />
              <span>
                {error.message}
                {error.detail && <span className="detail">{error.detail}</span>}
              </span>
            </span>
          )}
        </div>
        <div className="field">
          <label>Key file</label>
          <div className={cn("vb-keyfile", keyFile && "has")}>
            <FileKey />
            {keyFile ? (
              <>
                <span className="nm truncate" title={keyFile}>
                  {keyFile}
                </span>
                <span className="spacer" />
                {keyFile === vault.location.keyFile && (
                  <Badge title="The Key file that last unlocked this Vault file. Remove it, and unlock without it, to forget it.">Remembered</Badge>
                )}
                <button type="button" className="btn ghost sm icon" aria-label="Remove the Key file" onClick={() => form.setKeyFile(null)}>
                  <X />
                </button>
              </>
            ) : (
              <>
                <span>None (optional)</span>
                <span className="spacer" />
                <Button variant="ghost" size="sm" onClick={() => void form.chooseKeyFile()}>
                  Choose Key file…
                </Button>
              </>
            )}
          </div>
        </div>
        <Button type="submit" variant="primary" size="lg" disabled={busy}>
          {busy ? (
            <>
              <LoaderCircle className="vb-spin" /> Unlocking…
            </>
          ) : (
            <>
              Unlock <Kbd combo="Enter" />
            </>
          )}
        </Button>
        {busy ? (
          <div className="vstack gap-2">
            <div className="vb-progress" role="progressbar" aria-label="Deriving the key">
              <i />
            </div>
            <span className="hint text-center">Deriving the key. This can take a few seconds.</span>
          </div>
        ) : (
          <span className="hint text-center">
            <Kbd combo="lockAll" /> locks every Vault again
          </span>
        )}
      </form>
    </div>
  );
}
