// A row of the Entry detail's fields: label, value, its actions and copy button. Clicking the value
// copies it too, as the quick tiles do, unless the click ended a drag that selected some of it.

import type { ReactNode } from "react";
import { Check, Copy } from "lucide-react";

import type { CopyTarget } from "@/bindings";
import { cn } from "@/lib/utils";

/** Copies a field in Rust (`copyField`), flashing "Copied" on the row keyed `key`. */
export type CopyHandler = (field: CopyTarget, what: string, key: string) => Promise<void>;

/** Whether text is selected inside `element`: the click that ends dragging out a selection is no
 * request to copy the whole field over what the user selected. */
export function selectsTextIn(element: Element): boolean {
  const selection = window.getSelection();
  if (!selection || selection.isCollapsed) return false;
  return [selection.anchorNode, selection.focusNode].some((node) => node !== null && element.contains(node));
}

/** A row of `.vb-fields`: label, value, and its copy button, flashing "Copied". With `onCopy`,
 * clicking the value copies it, except on a link or button inside it, or to end a selection. */
export function FieldRow({
  label,
  copied,
  onCopy,
  actions,
  children,
}: {
  label: string;
  copied?: boolean;
  onCopy?: () => void;
  actions?: ReactNode;
  children: ReactNode;
}) {
  return (
    <div className={cn("vb-f", copied && "is-copied")}>
      <span className="k" title={label}>
        {label}
      </span>
      <span
        className={cn("v", onCopy && "can-copy")}
        onClick={
          onCopy &&
          ((event) => {
            if ((event.target as Element).closest("button, a, input")) return;
            if (selectsTextIn(event.currentTarget)) return;
            onCopy();
          })
        }
      >
        {children}
      </span>
      <span className="acts">
        {actions}
        {onCopy && (
          <button type="button" className="btn ghost sm icon" aria-label={`Copy ${label}`} title="Copy" onClick={onCopy}>
            <Copy />
          </button>
        )}
      </span>
      <span className="flash">
        <Check />
        Copied
      </span>
    </div>
  );
}
