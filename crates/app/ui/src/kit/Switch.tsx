import { Switch as SwitchPrimitive } from "radix-ui";

import { cn } from "@/lib/utils";

/** `.switch` for booleans. */
export function Switch({
  checked,
  onCheckedChange,
  label,
  describedBy,
  disabled,
  className,
}: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  label: string;
  /** The id of the text that explains the switch, which screen readers say after its label. */
  describedBy?: string;
  disabled?: boolean;
  className?: string;
}) {
  return (
    <SwitchPrimitive.Root
      checked={checked}
      onCheckedChange={onCheckedChange}
      disabled={disabled}
      aria-label={label}
      aria-describedby={describedBy}
      className={cn("switch focus-visible:outline-none focus-visible:shadow-[var(--ring)]", checked && "is-on", className)}
    />
  );
}

/** `.check`, a checkbox, with its label. A disabled one shows its state and can't change it. */
export function Check({
  checked,
  onCheckedChange,
  disabled,
  children,
  className,
}: {
  checked: boolean;
  onCheckedChange: (checked: boolean) => void;
  disabled?: boolean;
  children?: React.ReactNode;
  className?: string;
}) {
  return (
    <label className={cn("hstack cursor-default", disabled && "is-disabled", className)}>
      <button
        type="button"
        role="checkbox"
        aria-checked={checked}
        disabled={disabled}
        className={cn("check", checked && "is-on")}
        onClick={() => onCheckedChange(!checked)}
      />
      {children}
    </label>
  );
}
