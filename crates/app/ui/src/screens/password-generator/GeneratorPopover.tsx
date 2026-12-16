// Password generator A: a popover on the password field. Characters or a passphrase, starting
// from the settings General Settings saves, with presets; a preview coloured by kind of character
// with the recipe's strength, "Use password" to fill the field, Copy, and "Settings…" for the
// defaults in General Settings.
//
// What is changed here is for this password only: the settings keefast and the Companion
// extension generate with stay as they are unless the user saves these as the defaults. The
// passwords used or copied are listed under Recent, in the backend's memory, until a Vault locks.
//
// `Generator` is the generator itself, usable outside the popover.

import { type ReactNode, type RefObject, useEffect, useRef, useState } from "react";
import { CaseSensitive, CircleAlert, Copy, History, RefreshCw, Save, SlidersHorizontal, WholeWord } from "lucide-react";
import { useQuery, useQueryClient } from "@tanstack/react-query";

import { api, errorMessage } from "@/api";
import type { GeneratedPassword, GeneratorOptions, RecentPassword } from "@/bindings";
import { keys, useSettings } from "@/api/queries";
import { Button, IconButton, Kbd, Popover, PopoverAnchor, PopoverContent, PopoverTrigger, Segmented, StrengthMeter, Switch, toast } from "@/kit";
import { isTyping } from "@/lib/shortcuts";
import { cn } from "@/lib/utils";
import { copyValue } from "@/screens/vault-browser/actions";

import { applyPreset, CLASSES, PRESETS, presetOf, sameOptions, SEPARATORS, segments, sliderRange, toggleClass } from "./generator";
import "./password-generator.css";

const FALLBACK: GeneratorOptions = {
  mode: "characters",
  characters: { length: 20, lowercase: true, uppercase: true, digits: true, symbols: true, excludeLookalikes: false, exclude: "" },
  passphrase: { words: 6, separator: "-", capitalize: false, digit: false },
};

/** The password field (`children`, holding a `GeneratorTrigger`) with the popover under it.
 * `onOpenSettings` is its "Settings…" link, to General Settings' password generator section.
 *
 * Opening it moves the focus into it, onto the generator itself rather than its first control, so
 * its keys work at once, Ctrl G from the password field included: R generates another password
 * and Enter uses it, where they would otherwise type into the field. */
export function GeneratorPopover({
  open,
  onOpenChange,
  onUse,
  onOpenSettings,
  children,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  onUse: (password: string) => void;
  onOpenSettings?: () => void;
  children: ReactNode;
}) {
  const generator = useRef<HTMLDivElement>(null);
  return (
    <Popover open={open} onOpenChange={onOpenChange}>
      <PopoverAnchor asChild>{children}</PopoverAnchor>
      {open && (
        <PopoverContent
          align="end"
          className="gp"
          aria-label="Generate a password"
          onOpenAutoFocus={(event) => {
            event.preventDefault();
            generator.current?.focus({ preventScroll: true });
          }}
        >
          <Generator
            focusRef={generator}
            onUse={(password) => {
              onUse(password);
              onOpenChange(false);
            }}
            onOpenSettings={
              onOpenSettings &&
              (() => {
                onOpenChange(false);
                onOpenSettings();
              })
            }
          />
        </PopoverContent>
      )}
    </Popover>
  );
}

/** What opens the generator: a button inside the field. */
export const GeneratorTrigger = PopoverTrigger;

/** The generator itself, inside the popover or the standalone Password Generator
 * (`GeneratorDialog.tsx`), whose `useLabel` is "Copy password". `onUse` is its main button, left
 * out where there is nothing to do with the password but copy it. */
export function Generator({
  focusRef,
  onUse,
  onOpenSettings,
  useLabel = "Use password",
}: {
  /** The element its keys are listened on, focused when the popover opens. */
  focusRef: RefObject<HTMLDivElement | null>;
  onUse?: (password: string) => void;
  onOpenSettings?: () => void;
  useLabel?: string;
}) {
  const client = useQueryClient();
  const saved = useSettings().data?.generator;
  const limits = useQuery({ queryKey: keys.generatorLimits, queryFn: api.generatorLimits }).data;
  const [options, setOptions] = useState<GeneratorOptions>(() => saved ?? FALLBACK);
  const [result, setResult] = useState<GeneratedPassword | { error: string } | null>(null);
  const [recent, setRecent] = useState<RecentPassword[] | null>(null);
  const asked = useRef(0);

  const generate = async (with_: GeneratorOptions) => {
    const ask = ++asked.current;
    try {
      const generated = await api.generatePassword(with_);
      if (ask === asked.current) setResult(generated);
    } catch (error) {
      if (ask === asked.current) setResult({ error: errorMessage(error) });
    }
  };

  useEffect(() => {
    void generate(options);
    // Only on opening: changes generate as they are made.
  }, []);

  /** Changes the settings for this password, and generates with them. The saved ones stay. */
  const change = (next: GeneratorOptions) => {
    setOptions(next);
    void generate(next);
  };
  const changed = saved !== undefined && !sameOptions(options, saved);
  const saveAsDefault = async () => {
    try {
      await api.setGeneratorSettings(options);
      await client.invalidateQueries({ queryKey: keys.settings });
      toast("Saved as the generator's defaults, for keefast and the browser", { icon: "check" });
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  /** Gives the user the password: remembered under Recent until a Vault locks. */
  const give = (password: string) => void api.rememberGenerated(password).catch(() => {});
  const use = (password: string) => {
    give(password);
    onUse?.(password);
  };
  const copy = (password: string) => {
    give(password);
    void copyValue(password, "Password", true);
  };
  const showRecent = async () => {
    if (recent) return setRecent(null);
    try {
      setRecent(await api.recentPasswords());
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };

  const password = result && "password" in result ? result.password : null;
  const strength = result && "strength" in result ? result.strength : null;
  const error = result && "error" in result ? result.error : null;
  const passphrase = options.mode === "passphrase";
  const count = passphrase ? options.passphrase.words : options.characters.length;
  const setCount = (value: number) =>
    change(
      passphrase
        ? { ...options, passphrase: { ...options.passphrase, words: value } }
        : { ...options, characters: { ...options.characters, length: value } },
    );
  const range = sliderRange(options, limits);
  const shown = Math.min(Math.max(count, range.min), range.max);
  const fill = `${((shown - range.min) / Math.max(1, range.max - range.min)) * 100}%`;

  return (
    <div
      ref={focusRef}
      tabIndex={-1}
      className="outline-none"
      onKeyDown={(event) => {
        const target = event.target as HTMLElement;
        if (event.key === "Enter" && !(target instanceof HTMLButtonElement)) {
          event.preventDefault();
          if (password !== null && onUse) use(password);
        } else if ((event.key === "r" || event.key === "R") && !event.ctrlKey && !event.metaKey && !isTyping(target)) {
          event.preventDefault();
          void generate(options);
        }
      }}
    >
      <div className="gp-head">
        <Segmented
          label="Kind of password"
          value={options.mode}
          onValueChange={(mode) => change({ ...options, mode })}
          options={[
            { value: "characters", label: <><CaseSensitive className="ico-sm" />Characters</> },
            { value: "passphrase", label: <><WholeWord className="ico-sm" />Passphrase</> },
          ]}
        />
        <span className="spacer" />
        {onOpenSettings && (
          <Button variant="ghost" size="sm" title="The generator's defaults, in General Settings" onClick={onOpenSettings}>
            <SlidersHorizontal /> Settings…
          </Button>
        )}
      </div>
      <div className="gp-presets" role="group" aria-label="Presets">
        {PRESETS.map((preset) => (
          <button
            key={preset.value}
            type="button"
            title={preset.title}
            aria-pressed={presetOf(options) === preset.value}
            className={cn("gp-chip", presetOf(options) === preset.value && "is-on")}
            onClick={() => change(applyPreset(options, preset.value))}
          >
            {preset.label}
          </button>
        ))}
      </div>
      <div className="gp-prev">
        <div className={cn("pv", error && "err")} aria-live="polite">
          {error ? (
            <>
              <CircleAlert />
              <span>{error}</span>
            </>
          ) : password !== null ? (
            segments(password, options).map((segment, index) => (
              <span key={index} className={segment.kind === "digit" ? "d" : segment.kind === "symbol" ? "s" : segment.kind === "separator" ? "sep" : undefined}>
                {segment.text}
              </span>
            ))
          ) : null}
        </div>
        <div className="gp-prev-foot">
          <StrengthMeter
            strength={strength}
            extra={error ? undefined : passphrase ? `${options.passphrase.words} words` : `${options.characters.length} characters`}
            className="gp-strength"
          />
          <span className="spacer" />
          <IconButton size="sm" label="Copy" disabled={password === null} onClick={() => password !== null && copy(password)}>
            <Copy />
          </IconButton>
          <button type="button" className="btn ghost sm icon" aria-label="Regenerate" title="Regenerate (R)" disabled={!!error} onClick={() => void generate(options)}>
            <RefreshCw />
          </button>
        </div>
      </div>
      <div className="gp-body">
        <div className="vstack gap-2">
          <span className="gp-label">{passphrase ? "Words" : "Length"}</span>
          <div className="gp-row">
            <input
              type="range"
              className="gp-slider"
              aria-label={passphrase ? "Words" : "Length"}
              min={range.min}
              max={range.max}
              value={shown}
              style={{ "--fill": fill } as React.CSSProperties}
              onChange={(event) => setCount(Number(event.target.value))}
            />
            <NumberField
              label={passphrase ? "Words" : "Length"}
              value={count}
              max={passphrase ? (limits?.maxWords ?? 40) : (limits?.maxLength ?? 256)}
              onChange={setCount}
            />
          </div>
        </div>
        {passphrase ? (
          <div className="gp-row">
            <span className="gp-label flex-1">Separator</span>
            <label className="input mono gp-sep">
              <input
                aria-label="Separator"
                value={options.passphrase.separator}
                maxLength={3}
                spellCheck={false}
                onChange={(event) => change({ ...options, passphrase: { ...options.passphrase, separator: event.target.value } })}
              />
            </label>
            <div className="gp-seps">
              {SEPARATORS.map((separator) => (
                <button
                  key={separator}
                  type="button"
                  aria-pressed={options.passphrase.separator === separator}
                  aria-label={separator === " " ? "Space" : separator}
                  className={cn("gp-chip", options.passphrase.separator === separator && "is-on")}
                  onClick={() => change({ ...options, passphrase: { ...options.passphrase, separator } })}
                >
                  {separator === " " ? "␣" : separator}
                </button>
              ))}
            </div>
          </div>
        ) : null}
        {passphrase ? (
          <div className="gp-row">
            <Switch
              label="Capitalize words"
              checked={options.passphrase.capitalize}
              onCheckedChange={(capitalize) => change({ ...options, passphrase: { ...options.passphrase, capitalize } })}
            />
            <span className="text-sm">Capitals</span>
            <span className="spacer" />
            <Switch
              label="Add a digit"
              checked={options.passphrase.digit}
              onCheckedChange={(digit) => change({ ...options, passphrase: { ...options.passphrase, digit } })}
            />
            <span className="text-sm">A digit</span>
          </div>
        ) : (
          <>
            <div className="gp-chips">
              {CLASSES.map(([key, label]) => (
                <button
                  key={key}
                  type="button"
                  aria-pressed={options.characters[key]}
                  className={cn("gp-chip", options.characters[key] && "is-on")}
                  onClick={() => change(toggleClass(options, key))}
                >
                  {label}
                </button>
              ))}
            </div>
            <div className="gp-row">
              <Switch
                label="Exclude look-alikes"
                checked={options.characters.excludeLookalikes}
                onCheckedChange={(excludeLookalikes) => change({ ...options, characters: { ...options.characters, excludeLookalikes } })}
              />
              <span className="text-sm">Exclude look-alikes</span>
              <span className="gp-lookalikes">{limits?.lookalikes ?? "0O1Il|8B6G"}</span>
            </div>
            <div className="gp-row">
              <span className="text-sm flex-1">Leave out</span>
              <label className="input mono gp-exclude">
                <input
                  aria-label="Characters to leave out"
                  placeholder="e.g. <>&quot;'"
                  value={options.characters.exclude}
                  spellCheck={false}
                  onChange={(event) => change({ ...options, characters: { ...options.characters, exclude: event.target.value } })}
                />
              </label>
            </div>
          </>
        )}
      </div>
      {recent && (
        <div className="gp-recent" aria-label="Recent passwords">
          {recent.length === 0 ? (
            <div className="hint">Passwords you use or copy show here until a Vault locks.</div>
          ) : (
            recent.map((item, index) => (
              <div key={index} className="gp-recent-row">
                <span className="pv-sm truncate">{item.password}</span>
                <span className="hint">{ago(item.secondsAgo)}</span>
                <IconButton size="sm" label="Copy" onClick={() => copy(item.password)}>
                  <Copy />
                </IconButton>
                {onUse && (
                  <Button variant="ghost" size="sm" onClick={() => use(item.password)}>
                    Use
                  </Button>
                )}
              </div>
            ))
          )}
        </div>
      )}
      <div className="gp-foot">
        <Button variant="ghost" size="sm" aria-pressed={recent !== null} title="The passwords you used or copied, until a Vault locks" onClick={() => void showRecent()}>
          <History /> Recent
        </Button>
        {changed && (
          <Button variant="ghost" size="sm" title="Make these the defaults keefast and the browser generate with" onClick={() => void saveAsDefault()}>
            <Save /> Save as default
          </Button>
        )}
        <span className="spacer" />
        {onUse ? (
          <Button variant="primary" size="sm" disabled={password === null} onClick={() => password !== null && use(password)}>
            {useLabel} <Kbd combo="Enter" />
          </Button>
        ) : (
          <Button variant="primary" size="sm" disabled={password === null} onClick={() => password !== null && copy(password)}>
            <Copy /> Copy
          </Button>
        )}
      </div>
    </div>
  );
}

/** A small number field that lets the user type freely and says out-of-range values as the
 * generator's error rather than clamping them away. */
function NumberField({ label, value, max, onChange }: { label: string; value: number; max: number; onChange: (value: number) => void }) {
  const [text, setText] = useState(String(value));
  useEffect(() => setText(String(value)), [value]);
  return (
    <label className="input gp-num">
      <input
        aria-label={label}
        inputMode="numeric"
        value={text}
        onChange={(event) => {
          const typed = event.target.value.replace(/[^0-9]/g, "").slice(0, String(max).length + 1);
          setText(typed);
          if (typed !== "") onChange(Number(typed));
        }}
        onBlur={() => setText(String(value))}
      />
    </label>
  );
}

/** How long ago, briefly: "now", "4 min", "2 h". */
function ago(seconds: number): string {
  if (seconds < 60) return "now";
  if (seconds < 3600) return `${Math.floor(seconds / 60)} min`;
  return `${Math.floor(seconds / 3600)} h`;
}
