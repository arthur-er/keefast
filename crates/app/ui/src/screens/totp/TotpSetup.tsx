// TOTP B: the setup that expands inline under the TOTP field, in the Entry's detail and in Entry
// editor A. A secret key with its settings, or an otpauth:// URI that brings its own, typed,
// pasted, or read from a picture of the site's QR code (pasted, dropped on the panel or chosen);
// the code they make shows live before saving, and copies with a click. Saving and removing are
// the caller's: at once on a saved Entry, or with the Entry for a new one.
//
// The secret key is masked until the user shows it, and masked again when the window loses
// focus. A saved Entry's TOTP can be moved to a phone: its QR code shows on a click, and hides
// with the window's focus as the key does; its URI and key copy through keefast's clipboard. A
// picture is read by the backend, in memory, and never kept (ADR 0004, update "TOTP QR codes").

import { useEffect, useRef, useState } from "react";
import { CircleAlert, ClipboardPaste, Copy, Eye, EyeOff, ImageUp, Link, QrCode, Timer, Trash2, X } from "lucide-react";

import { api, errorMessage } from "@/api";
import type { TotpCodeView, TotpQrView, TotpSetup as Setup } from "@/bindings";
import { useTotpCode } from "@/api/queries";
import { Button, IconButton, Kbd, Segmented, toast } from "@/kit";
import { allPictures, useDropZone } from "@/lib/drops";
import { cn } from "@/lib/utils";
import { copied, copyValue } from "@/screens/vault-browser/actions";
import { useShell } from "@/shell/state";

import { ALGORITHMS, EMPTY_SETUP, errorField, pictureOf, splitCode, uriSettings } from "./totp";
import "./totp.css";

export function TotpSetupPanel({
  title,
  load,
  initial,
  onSave,
  onRemove,
  onClose,
  removeLabel = "Remove TOTP",
  note = "Saved with the Entry, encrypted like its password.",
  confirmRemove,
  saved,
}: {
  /** "Set up TOTP", or "TOTP settings" for an Entry that has TOTP. */
  title: string;
  /** Reads the settings to start from (the Entry's, secret included), if it has any. */
  load?: () => Promise<Setup | null>;
  initial?: Setup | null;
  /** Saves the settings; a thrown error shows by the control it is about. */
  onSave: (setup: Setup) => Promise<void>;
  /** Shown when the Entry has TOTP. */
  onRemove?: () => Promise<void>;
  onClose: () => void;
  removeLabel?: string;
  note?: string;
  /** Asks before removing, saying this: removing a saved Entry's TOTP can't be undone here. */
  confirmRemove?: string;
  /** The saved Entry whose TOTP this is, to show it as a QR code or copy it to a phone. */
  saved?: { vault: number; entry: string };
}) {
  const { actions } = useShell();
  const [setup, setSetup] = useState<Setup>(initial ?? EMPTY_SETUP);
  const [loaded, setLoaded] = useState(!load);
  const [tried, setTried] = useState(false);
  const [saveError, setSaveError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [showSecret, setShowSecret] = useState(false);
  const [reading, setReading] = useState(false);
  const secretField = useRef<HTMLInputElement>(null);
  const touched = useRef(false);

  // The secret key goes back under its mask when the window is left.
  useEffect(() => {
    const hide = () => setShowSecret(false);
    window.addEventListener("blur", hide);
    return () => window.removeEventListener("blur", hide);
  }, []);

  useEffect(() => {
    if (!load) return void secretField.current?.focus();
    let live = true;
    load()
      // What the user typed meanwhile wins.
      .then((found) => live && found && !touched.current && setSetup(found))
      .catch((error) => live && toast(errorMessage(error), { icon: "error" }))
      .finally(() => {
        if (!live) return;
        setLoaded(true);
        requestAnimationFrame(() => secretField.current?.focus());
      });
    return () => {
      live = false;
    };
    // The panel loads once, as it opens.
  }, []);

  const preview = usePreview(setup, loaded);
  const fromUri = uriSettings(setup.secretOrUri);
  const error = saveError ?? (tried && preview.error) ?? null;
  const errorAt = error ? errorField(error) : null;
  const change = (next: Partial<Setup>) => {
    touched.current = true;
    setSetup((current) => ({ ...current, ...next }));
    setSaveError(null);
  };

  const save = async () => {
    setTried(true);
    if (busy) return;
    setBusy(true);
    try {
      await onSave(setup);
    } catch (thrown) {
      setSaveError(errorMessage(thrown));
    } finally {
      setBusy(false);
    }
  };
  /** Fills the form in from a QR code's picture, read by the backend. */
  const readPicture = async (read: () => Promise<string | null>) => {
    setReading(true);
    try {
      const uri = await read();
      if (uri !== null) {
        change({ secretOrUri: uri });
        toast("Read the TOTP from the QR code", { icon: QrCode });
      }
    } catch (error) {
      setSaveError(errorMessage(error));
    } finally {
      setReading(false);
      secretField.current?.focus();
    }
  };
  const paste = async () => {
    try {
      // A copied screenshot of the site's QR code, or else text.
      const picture = await clipboardPicture();
      if (picture) return void readPicture(async () => api.readTotpQrPicture(await pictureOf(picture)));
      const text = await navigator.clipboard.readText();
      if (text.trim()) change({ secretOrUri: text.trim() });
      secretField.current?.focus();
    } catch {
      toast("keefast can't read the clipboard here: paste with Ctrl V.", { icon: "info" });
      secretField.current?.focus();
    }
  };
  const drop = useDropZone({
    accepts: allPictures,
    onDrop: (dropped) => void readPicture(() => api.readDroppedTotpQr(dropped.drop)),
  });
  const remove = async () => {
    if (!onRemove) return;
    setBusy(true);
    try {
      await onRemove();
    } catch (thrown) {
      toast(errorMessage(thrown), { icon: "error" });
    } finally {
      setBusy(false);
    }
  };

  const errorLine = (at: "secret" | "digits" | "period") =>
    errorAt === at && (
      <div className="error-msg" role="alert">
        <CircleAlert />
        {error}
      </div>
    );

  return (
    <div
      {...drop.props}
      className={cn("ix", drop.over && "is-drop")}
      role="group"
      aria-label={title}
      onPaste={(event) => {
        // Ctrl V with a picture on the clipboard: a screenshot of the QR code.
        const picture = [...event.clipboardData.files].find((file) => file.type.startsWith("image/"));
        if (!picture) return;
        event.preventDefault();
        void readPicture(async () => api.readTotpQrPicture(await pictureOf(picture)));
      }}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          event.preventDefault();
          event.stopPropagation();
          onClose();
        } else if (event.key === "Enter" && !(event.target instanceof HTMLButtonElement)) {
          event.preventDefault();
          void save();
        }
      }}
    >
      <div className="ix-head">
        <h3>{title}</h3>
        <span className="spacer" />
        <IconButton size="sm" label="Close (Esc)" onClick={onClose}>
          <X />
        </IconButton>
      </div>
      <div className="ix-body">
        <div className="tf">
          <div className="field">
            <label htmlFor="tt-secret">Secret key or otpauth:// URI</label>
            <div className={cn("input mono", errorAt === "secret" && "invalid")}>
              <input
                id="tt-secret"
                ref={secretField}
                type={showSecret ? "text" : "password"}
                value={setup.secretOrUri}
                placeholder={loaded ? "e.g. JBSWY3DPEHPK3PXP" : "…"}
                spellCheck={false}
                autoComplete="off"
                aria-invalid={errorAt === "secret" || undefined}
                onChange={(event) => change({ secretOrUri: event.target.value })}
              />
              <IconButton size="sm" label={showSecret ? "Hide the secret key" : "Show the secret key"} onClick={() => setShowSecret(!showSecret)}>
                {showSecret ? <EyeOff /> : <Eye />}
              </IconButton>
              <Button variant="ghost" size="sm" disabled={reading} title="Paste the secret key, the URI, or a screenshot of the QR code" onClick={() => void paste()}>
                <ClipboardPaste /> Paste
              </Button>
              <Button
                variant="ghost"
                size="sm"
                className="-mr-1.5"
                disabled={reading}
                title="Read the QR code from a picture, such as a saved screenshot"
                onClick={() => void readPicture(() => api.pickTotpQrPicture())}
              >
                <ImageUp /> Picture…
              </Button>
            </div>
            {errorLine("secret") ||
              (fromUri ? (
                <div className="tf-uri">
                  <Link />
                  <span>
                    From the URI: <b>{fromUri.issuer ?? "Unknown issuer"}</b>
                    {fromUri.account && ` · ${fromUri.account}`}. Digits, period and algorithm come from it too.
                  </span>
                </div>
              ) : (
                <div className="hint">
                  {drop.over
                    ? "Drop the picture to read its QR code."
                    : "Paste a screenshot of the site's QR code or its otpauth:// URI, drop a picture of it here, or type its secret key and settings."}
                </div>
              ))}
          </div>
          <div className="tf-grid">
            <div className="field">
              <label htmlFor="tt-digits">Digits</label>
              <div className={cn("input mono", errorAt === "digits" && "invalid", fromUri && "is-off")}>
                <input
                  id="tt-digits"
                  inputMode="numeric"
                  value={fromUri ? (fromUri.digits ?? "6") : setup.digits}
                  disabled={!!fromUri}
                  onChange={(event) => change({ digits: event.target.value })}
                />
              </div>
            </div>
            <div className="field">
              <label htmlFor="tt-period">Period (seconds)</label>
              <div className={cn("input mono", errorAt === "period" && "invalid", fromUri && "is-off")}>
                <input
                  id="tt-period"
                  inputMode="numeric"
                  value={fromUri ? (fromUri.period ?? "30") : setup.period}
                  disabled={!!fromUri}
                  onChange={(event) => change({ period: event.target.value })}
                />
              </div>
            </div>
            <div className="field">
              <label>Algorithm</label>
              <Segmented
                label="Algorithm"
                className={cn(fromUri && "is-off")}
                value={fromUri ? (fromUri.algorithm ?? "sha1") : setup.algorithm}
                onValueChange={(algorithm) => change({ algorithm })}
                options={ALGORITHMS}
              />
            </div>
          </div>
          {errorLine("digits")}
          {errorLine("period")}
          <Preview code={preview.code} />
          {saved && <MoveToPhone vault={saved.vault} entry={saved.entry} />}
        </div>
      </div>
      <div className="ix-foot">
        {onRemove ? (
          <Button
            variant="dangerGhost"
            size="sm"
            disabled={busy}
            onClick={() =>
              confirmRemove
                ? actions.confirm({
                    title: "Remove TOTP?",
                    description: confirmRemove,
                    confirmLabel: "Remove",
                    danger: true,
                    onConfirm: () => void remove(),
                  })
                : void remove()
            }
          >
            <Trash2 /> {removeLabel}
          </Button>
        ) : (
          <span className="hint">{note}</span>
        )}
        <span className="spacer" />
        <Button variant="ghost" size="sm" onClick={onClose}>
          Cancel <Kbd combo="Escape" />
        </Button>
        <Button variant="primary" size="sm" disabled={busy || !loaded} onClick={() => void save()}>
          {onRemove ? "Save" : "Set up TOTP"} <Kbd combo="Enter" />
        </Button>
      </div>
    </div>
  );
}

/** A picture on the clipboard, such as a copied screenshot, where the webview may read it. */
async function clipboardPicture(): Promise<Blob | null> {
  if (!navigator.clipboard?.read) return null;
  try {
    for (const item of await navigator.clipboard.read()) {
      const type = item.types.find((candidate) => candidate.startsWith("image/"));
      if (type) return await item.getType(type);
    }
  } catch {
    // The webview may refuse to read anything but text: Ctrl V still pastes a picture.
  }
  return null;
}

/** A saved Entry's TOTP, to move to a phone: its QR code, shown on a click and hidden when the
 * window loses focus, and its URI and secret key to copy. Neither is kept: the QR code is asked
 * of the backend each time it is shown. */
export function MoveToPhone({ vault, entry }: { vault: number; entry: string }) {
  const [qr, setQr] = useState<TotpQrView | null>(null);
  useEffect(() => {
    if (!qr) return;
    const hide = () => setQr(null);
    window.addEventListener("blur", hide);
    return () => window.removeEventListener("blur", hide);
  }, [qr]);
  // Gone with the panel: the Entry closing, or its Vault locking.
  useEffect(() => () => setQr(null), []);
  const show = async () => {
    try {
      setQr(await api.showTotpQr(vault, entry));
    } catch (error) {
      toast(errorMessage(error), { icon: "error" });
    }
  };
  return (
    <div className="tt-move">
      <div className="tt-move-head">
        <span className="lbl">Move to a phone</span>
        <span className="spacer" />
        <Button variant="ghost" size="sm" aria-pressed={qr !== null} onClick={() => (qr ? setQr(null) : void show())}>
          <QrCode /> {qr ? "Hide QR code" : "Show QR code"}
        </Button>
        <Button variant="ghost" size="sm" onClick={() => void copied(api.copyTotpSecret(vault, entry, "uri"), "TOTP URI")}>
          <Copy /> URI
        </Button>
        <Button variant="ghost" size="sm" onClick={() => void copied(api.copyTotpSecret(vault, entry, "secret"), "TOTP secret key")}>
          <Copy /> Secret key
        </Button>
      </div>
      {qr && (
        <div className="tt-qr">
          <svg role="img" aria-label="The TOTP's QR code" viewBox={`-4 -4 ${qr.size + 8} ${qr.size + 8}`} shapeRendering="crispEdges">
            <rect x={-4} y={-4} width={qr.size + 8} height={qr.size + 8} fill="#fff" />
            <path d={qr.path} fill="#000" />
          </svg>
          <span className="hint">Scan it with the phone's authenticator app. It holds the secret key: it hides when you leave keefast.</span>
        </div>
      )}
    </div>
  );
}

/** The code the settings make now, asked of the backend as they change and as each code runs
 * out. */
function usePreview(setup: Setup, enabled: boolean): { code: TotpCodeView | null; error: string | null } {
  const [state, setState] = useState<{ code: TotpCodeView | null; error: string | null }>({ code: null, error: null });
  const [tick, setTick] = useState(0);
  const key = JSON.stringify(setup);
  useEffect(() => {
    if (!enabled) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const delay = setTimeout(() => {
      api
        .previewTotp(setup)
        .then((code) => {
          if (!live) return;
          setState({ code, error: null });
          timer = setTimeout(() => setTick((n) => n + 1), code.remaining * 1000);
        })
        .catch((error) => live && setState({ code: null, error: errorMessage(error) }));
    }, 120);
    return () => {
      live = false;
      clearTimeout(delay);
      clearTimeout(timer);
    };
    // `key` stands for the setup.
  }, [key, enabled, tick]);
  return state;
}

function Preview({ code }: { code: TotpCodeView | null }) {
  const left = useCountdown(code);
  if (!code) {
    return (
      <div className="tt-prev is-empty">
        <Timer />
        <span>The current code shows here once the secret key is valid.</span>
      </div>
    );
  }
  const [a, b] = splitCode(code.code);
  return (
    <div className={cn("tt-prev", left <= 5 && "is-low")}>
      <span className="lbl">Code now</span>
      <button
        type="button"
        className="tt-code tt-copy"
        title="Copy the code, to finish setting up TOTP on the site"
        aria-label={`Copy the code ${code.code}`}
        onClick={() => void copyValue(code.code, "TOTP code", true)}
      >
        <span>{a}</span>
        <span>{b}</span>
        <Copy className="ico-sm" />
      </button>
      <span className="spacer" />
      <span className="ring" style={{ "--p": left / code.period } as React.CSSProperties} />
      <span className="tt-secs">{left} s</span>
    </div>
  );
}

/** Seconds left of `code`, counting down each second. */
function useCountdown(code: TotpCodeView | null): number {
  const [left, setLeft] = useState(code?.remaining ?? 0);
  useEffect(() => {
    setLeft(code?.remaining ?? 0);
    if (!code) return;
    const timer = setInterval(() => setLeft((value) => Math.max(0, value - 1)), 1000);
    return () => clearInterval(timer);
  }, [code]);
  return left;
}

/** The Entry's TOTP code now, its countdown ring and seconds: TOTP as a field. */
export function LiveTotp({ vault, entry, className }: { vault: number; entry: string; className?: string }) {
  const totp = useTotpCode(vault, entry);
  const code = totp.data ?? null;
  const left = useCountdown(code);
  if (!code) return <span className={cn("tt-live subtle", className)}>…</span>;
  const [a, b] = splitCode(code.code);
  return (
    <span className={cn("tt-live", left <= 5 && "is-low", className)}>
      <span className="ring" style={{ "--p": left / code.period } as React.CSSProperties} />
      <span className="tt-code">
        <span>{a}</span>
        <span>{b}</span>
      </span>
      <span className="tt-secs">{left} s</span>
      <span className="tt-next">
        Next <span className="mono">{splitCode(code.next).join(" ")}</span>
      </span>
    </span>
  );
}
