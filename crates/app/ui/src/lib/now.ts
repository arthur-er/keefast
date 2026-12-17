// The time, kept current for what says how long ago something was, or how long until it is due.

import { useEffect, useLayoutEffect, useState } from "react";

/** Seconds since 1970, UTC, updated every `every` milliseconds while the component is shown. */
export function useNow(every = 30_000): number {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now() / 1000), every);
    return () => clearInterval(timer);
  }, [every]);
  return now;
}

/** Whole seconds left until `deadline` (milliseconds since 1970), ticking down while it is
 * ahead; `null` without one, or once it has passed. Counted here, not asked of the backend. */
export function useSecondsLeft(deadline: number | null): number | null {
  const [now, setNow] = useState(() => Date.now());
  // Before painting, so a new deadline isn't counted from a stale time.
  useLayoutEffect(() => {
    if (deadline === null) return;
    const tick = () => setNow(Date.now());
    tick();
    // Several times a second, so each second shows when it begins rather than up to one late.
    const timer = setInterval(tick, 250);
    return () => clearInterval(timer);
  }, [deadline]);
  if (deadline === null) return null;
  const left = Math.ceil((deadline - now) / 1000);
  return left > 0 ? left : null;
}
