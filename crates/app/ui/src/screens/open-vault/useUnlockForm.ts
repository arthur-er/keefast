// Unlocking a Vault file, as Open a Vault's unlock pane and the Locked Vault card both do it: the
// master password and Key file typed or chosen, the Key file keefast remembers for the Vault file
// to start with, a Key file dropped on the window to fill in, and after a wrong key the field
// shaken, focused and selected for the next try.

import { useEffect, useRef, useState } from "react";

import { ApiError, api, errorMessage, onEvent } from "@/api";
import type { Location } from "@/bindings";

export interface UnlockForm {
  password: string;
  setPassword(password: string): void;
  keyFile: string | null;
  setKeyFile(path: string | null): void;
  busy: boolean;
  error: ApiError | null;
  /** Goes up with each wrong key, to shake the field again. */
  shake: number;
  /** The master password input, focused and selected after a wrong key. */
  inputRef: React.RefObject<HTMLInputElement | null>;
  unlock(): Promise<void>;
  chooseKeyFile(): Promise<void>;
}

/** The unlock form of the Vault file at `location`. `onUnlocked` runs once it is unlocked; not when
 * the OS locked while the key was derived, which leaves it as it was. */
export function useUnlockForm(location: Location, initialKeyFile: string | null, onUnlocked?: () => void): UnlockForm {
  const [password, setPassword] = useState("");
  const [keyFile, setKeyFile] = useState<string | null>(initialKeyFile);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<ApiError | null>(null);
  const [shake, setShake] = useState(0);
  const inputRef = useRef<HTMLInputElement | null>(null);

  // A Key file dropped on the window fills the field; nothing unlocks until the user says so.
  useEffect(() => onEvent("filesDropped", (dropped) => dropped.keyFile && setKeyFile(dropped.keyFile)), []);

  // After a wrong key, the field is ready for the next try with what was typed selected.
  useEffect(() => {
    if (shake === 0) return;
    inputRef.current?.focus();
    inputRef.current?.select();
  }, [shake]);

  const unlock = async () => {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      const unlocked = await api.unlockVault({ provider: location.provider, path: location.path }, { password, keyFile });
      setPassword("");
      // `null`: the OS locked while the key was derived, so the Vault stays locked, to unlock again.
      if (unlocked !== null) onUnlocked?.();
    } catch (failure) {
      const apiError = failure instanceof ApiError ? failure : new ApiError({ kind: "unavailable", message: errorMessage(failure), detail: null });
      setError(apiError);
      if (apiError.kind === "wrongKey") setShake((count) => count + 1);
    } finally {
      setBusy(false);
    }
  };

  const chooseKeyFile = async () => {
    const picked = await api.chooseKeyFile().catch(() => null);
    if (picked) setKeyFile(picked);
  };

  return { password, setPassword, keyFile, setKeyFile, busy, error, shake, inputRef, unlock, chooseKeyFile };
}
