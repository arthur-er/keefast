// Entry editor A: a custom field's value. One line, or several for a field that holds a block of
// text (an SSH key, recovery codes), as the user switches it; masked while protected unless
// shown; copied as it is, saved or not; and filled from the password generator, as the password
// is.

import { Copy, Eye, EyeOff, TextWrap, WandSparkles } from "lucide-react";

import { IconButton } from "@/kit";
import { cn } from "@/lib/utils";
import { GeneratorPopover, GeneratorTrigger } from "@/screens/password-generator/GeneratorPopover";

import type { FieldRow } from "./draft";

export function CustomFieldValue({
  row,
  shown,
  multiline,
  generatorOpen,
  onChange,
  onReveal,
  onShow,
  onMultiline,
  onCopy,
  onGeneratorOpen,
  onOpenSettings,
}: {
  row: FieldRow;
  /** Whether a protected value shows, rather than its mask. */
  shown: boolean;
  multiline: boolean;
  generatorOpen: boolean;
  onChange: (value: string) => void;
  /** Fills the saved value in, the first time the user wants it. */
  onReveal: () => void;
  onShow: (show: boolean) => void;
  onMultiline: (multiline: boolean) => void;
  onCopy: () => void;
  onGeneratorOpen: (open: boolean) => void;
  onOpenSettings: () => void;
}) {
  const label = `${row.name || "Field"} value`;
  // A protected value stays on one masked line until it is shown.
  const lines = multiline && (!row.protected || shown);
  return (
    <GeneratorPopover
      open={generatorOpen}
      onOpenChange={onGeneratorOpen}
      onUse={(value) => {
        onChange(value);
        if (row.protected) onShow(true);
      }}
      onOpenSettings={onOpenSettings}
    >
      <div className={cn("gi-group", lines && "is-multiline", generatorOpen && "is-open")}>
        {lines ? (
          <textarea
            aria-label={label}
            className={cn(row.protected && "mono", row.value === null && "kept")}
            rows={3}
            value={row.value ?? ""}
            placeholder={row.value === null ? "••••••••••" : "Value"}
            spellCheck={false}
            onFocus={onReveal}
            onChange={(event) => onChange(event.target.value)}
          />
        ) : (
          <input
            aria-label={label}
            className={cn(row.protected && "mono", row.value === null && "kept")}
            type={!row.protected || shown ? "text" : "password"}
            value={row.value ?? ""}
            placeholder={row.value === null ? "••••••••••" : "Value"}
            spellCheck={false}
            autoComplete="off"
            onFocus={onReveal}
            onChange={(event) => onChange(event.target.value)}
          />
        )}
        <IconButton
          size="sm"
          label={multiline ? "One line" : "Several lines"}
          aria-pressed={multiline}
          className={cn(multiline && "is-on")}
          onClick={() => {
            if (!multiline) onReveal();
            onMultiline(!multiline);
          }}
        >
          <TextWrap />
        </IconButton>
        {row.protected && (
          <IconButton size="sm" label={shown ? "Hide" : "Show"} onClick={() => onShow(!shown)}>
            {shown ? <EyeOff /> : <Eye />}
          </IconButton>
        )}
        <IconButton size="sm" label="Copy" disabled={row.value === ""} onClick={onCopy}>
          <Copy />
        </IconButton>
        <GeneratorTrigger asChild>
          <IconButton size="sm" label="Generate a value" aria-expanded={generatorOpen}>
            <WandSparkles />
          </IconButton>
        </GeneratorTrigger>
      </div>
    </GeneratorPopover>
  );
}
