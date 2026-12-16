// A wait the user types, for one General Settings doesn't offer: "90 s", "10 min", "2 h". Takes the
// place of the wait's menu until set or given up (Escape).

import { useState } from "react";

import { Button } from "@/kit";
import { cn } from "@/lib/utils";

import { parseWait } from "./waits";

export function CustomWait({ label, unit, onSet, onCancel }: { label: string; unit: 1 | 60; onSet: (seconds: number) => void; onCancel: () => void }) {
  const [text, setText] = useState("");
  const seconds = parseWait(text, unit);
  const invalid = text.trim() !== "" && seconds === null;
  const set = () => seconds !== null && onSet(seconds);
  return (
    <span className="hstack gap-1.5">
      <span className={cn("input w-[110px]", invalid && "is-invalid")}>
        <input
          autoFocus
          value={text}
          placeholder={unit === 60 ? "10 min" : "90 s"}
          aria-label={`${label}, as "90 s", "10 min" or "2 h"`}
          aria-invalid={invalid}
          title={invalid ? "A wait from 1 s to 24 h, as 90 s, 10 min or 2 h" : undefined}
          spellCheck={false}
          onChange={(event) => setText(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter") set();
            if (event.key === "Escape") {
              // Gives up the wait typed, not the page.
              event.preventDefault();
              event.stopPropagation();
              onCancel();
            }
          }}
        />
      </span>
      <Button size="sm" disabled={seconds === null} onClick={set}>
        Set
      </Button>
      <Button size="sm" variant="ghost" onClick={onCancel}>
        Cancel
      </Button>
    </span>
  );
}

