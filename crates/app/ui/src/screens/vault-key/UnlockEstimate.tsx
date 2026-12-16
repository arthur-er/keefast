// How long unlocking takes with encryption settings, measured on this machine: in Change master
// key and encryption, and in New Vault.

import { useEffect, useState } from "react";
import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { api } from "@/api";
import type { EncryptionSettings } from "@/bindings";
import { keys } from "@/api/queries";
import { cn } from "@/lib/utils";

import { unlockTimeLabel } from "./encryption";
import "./vault-key.css";

/** How long the time is measured after the user stops typing a number. */
const ESTIMATE_DELAY_MS = 300;

/** "Unlocking takes about 0.4 s on this machine" for the settings as they are, measured once the
 * user stops changing them; the last estimate stays, dimmed, while the next is measured. */
export function UnlockEstimate({ settings }: { settings: EncryptionSettings }) {
  const [measured, setMeasured] = useState(settings);
  const key = JSON.stringify(settings.kdf);
  useEffect(() => {
    const timer = setTimeout(() => setMeasured(settings), ESTIMATE_DELAY_MS);
    return () => clearTimeout(timer);
    // `settings` is a new object each render; its KDF is what is measured.
  }, [key]);
  const estimate = useQuery({
    queryKey: keys.unlockTime(measured.kdf),
    queryFn: () => api.estimateUnlockTime(measured),
    placeholderData: keepPreviousData,
  });
  if (estimate.isError || estimate.data == null) return null;
  const stale = estimate.isPlaceholderData || key !== JSON.stringify(measured.kdf);
  return (
    <div className={cn("kc-est", stale && "is-stale")} aria-live="polite">
      <span className="k">Unlocking takes about</span>
      <span className="v mono">{unlockTimeLabel(estimate.data)}</span>
      <span className="bar" aria-hidden>
        <i style={{ width: `${Math.min(100, estimate.data * 40)}%` }} />
      </span>
      <span className="k">on this machine</span>
    </div>
  );
}
