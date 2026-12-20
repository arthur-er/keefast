// The menu General Settings picks a wait from, for the idle lock and clearing the clipboard: the
// waits offered, the one chosen if it isn't one of them, and a Custom… one the user types.

import { useState } from "react";
import { Check as CheckIcon, ChevronsUpDown } from "lucide-react";
import { DropdownMenu as MenuPrimitive } from "radix-ui";

import { Menu, MenuContent, MenuLabel, MenuSeparator, MenuTrigger } from "@/kit";
import { cn } from "@/lib/utils";

import { CustomWait } from "./CustomWait";
import { describeWait, type Wait, waitsWith } from "./waits";

export function WaitPicker({ label, offered, value, onChange }: { label: string; offered: readonly Wait[]; value: Wait; onChange: (wait: Wait) => void }) {
  const waits = waitsWith(offered, value);
  const [custom, setCustom] = useState(false);
  if (custom) {
    // Minutes for the idle lock, whose waits are minutes long; seconds for the clipboard.
    const unit = offered.some((wait) => wait !== null && wait >= 3600) ? 60 : 1;
    const set = (seconds: number) => {
      setCustom(false);
      onChange(seconds);
    };
    return <CustomWait label={label} unit={unit} onSet={set} onCancel={() => setCustom(false)} />;
  }
  return (
    <Menu>
      <MenuTrigger asChild>
        <button type="button" className="dd" aria-label={`${label}: ${describeWait(value)}`}>
          <span>{describeWait(value)}</span>
          <ChevronsUpDown />
        </button>
      </MenuTrigger>
      <MenuContent align="end" className="dd-menu min-w-[160px]">
        <MenuLabel>{label}</MenuLabel>
        <MenuPrimitive.RadioGroup value={String(value)} onValueChange={(next) => onChange(next === "null" ? null : Number(next))}>
          {waits.map((wait) => (
            <WaitItem key={String(wait)} wait={wait} chosen={wait === value} />
          ))}
        </MenuPrimitive.RadioGroup>
        <MenuSeparator />
        <MenuPrimitive.Item className="menu-item outline-none data-[highlighted]:bg-bg-active" onSelect={() => setCustom(true)}>
          Custom…
        </MenuPrimitive.Item>
      </MenuContent>
    </Menu>
  );
}

function WaitItem({ wait, chosen }: { wait: Wait; chosen: boolean }) {
  return (
    <>
      {wait === null && <MenuSeparator />}
      <MenuPrimitive.RadioItem value={String(wait)} className={cn("menu-item outline-none data-[highlighted]:bg-bg-active", chosen && "is-active")}>
        {describeWait(wait)}
        <MenuPrimitive.ItemIndicator className="chk">
          <CheckIcon />
        </MenuPrimitive.ItemIndicator>
      </MenuPrimitive.RadioItem>
    </>
  );
}
