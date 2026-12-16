// Renaming a paired browser in Vault settings: in place of its name until saved or given up
// (Escape). The browser keeps working: it still says who it is by the name it was paired with.

import { useState } from "react";

import { api, errorMessage } from "@/api";
import type { PairingView, VaultId } from "@/bindings";
import { Button } from "@/kit";

/** Why `to` can't be the Pairing's new name, if it can't: names are unique in a Vault. */
export function renameProblem(to: string, pairing: PairingView, others: readonly PairingView[]): string | null {
  const name = to.trim();
  if (!name) return "Give this browser a name.";
  const taken = others.some((other) => other.name !== pairing.name && (other.name === name || other.shownName === name));
  return taken ? "This Vault already has a browser with this name." : null;
}

export function RenamePairing({
  vault,
  pairing,
  others,
  onDone,
}: {
  vault: VaultId;
  pairing: PairingView;
  others: readonly PairingView[];
  onDone: () => void;
}) {
  const [text, setText] = useState(pairing.shownName);
  const [error, setError] = useState<string | null>(null);
  const problem = renameProblem(text, pairing, others);
  const save = async () => {
    if (problem) return setError(problem);
    try {
      await api.renamePairing(vault, pairing.name, text.trim());
      onDone();
    } catch (failure) {
      setError(errorMessage(failure));
    }
  };
  return (
    <div className="vstack gap-1">
      <div className="hstack gap-1.5">
        <span className="input w-[200px]">
          <input
            autoFocus
            value={text}
            aria-label={`New name for ${pairing.shownName}`}
            aria-invalid={error !== null}
            spellCheck={false}
            onChange={(event) => {
              setText(event.target.value);
              setError(null);
            }}
            onKeyDown={(event) => {
              if (event.key === "Enter") void save();
              if (event.key === "Escape") {
                event.preventDefault();
                event.stopPropagation();
                onDone();
              }
            }}
          />
        </span>
        <Button size="sm" variant="primary" disabled={problem !== null} onClick={() => void save()}>
          Save
        </Button>
        <Button size="sm" variant="ghost" onClick={onDone}>
          Cancel
        </Button>
      </div>
      {(error ?? (text.trim() !== pairing.shownName ? problem : null)) && (
        <div className="desc text-danger" role="alert">
          {error ?? problem}
        </div>
      )}
    </div>
  );
}
