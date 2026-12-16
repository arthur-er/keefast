// Filling a single field (username, password, TOTP or generated password) into the element
// the user right-clicked, falling back to the page's detected form fields when no suitable
// element was targeted. Runs in the page's isolated world, injected only on demand (ADR 0007).
import {
  TEXT_TYPES,
  deepActiveElement,
  fillNewPassword,
  fillTotp,
  fillable,
  findLoginFields,
  findNewPasswordFields,
  findTotpFields,
  isInput,
  setValue,
} from "./forms";

/** Which part of an Entry to fill into a page. */
export type FillPart = "login" | "username" | "password" | "totp";

/** Input types that can receive a username when targeted directly by a right-click. */
const USERNAME_TARGET_TYPES = new Set([...TEXT_TYPES, "search", "url"]);
/** Input types that can receive a password when targeted directly by a right-click. */
const PASSWORD_TARGET_TYPES = new Set(["password", "text"]);
/** Input types that can receive a TOTP code when targeted directly by a right-click. */
const TOTP_TARGET_TYPES = new Set(["text", "tel", "number", "password"]);

declare global {
  // In the extension's isolated world: shared between fields.js and page.js so a right-click
  // before page.js runs is still remembered when Field icons are enabled.
  var keefastContextTarget: { element?: HTMLInputElement; watching: boolean } | undefined;
  // Likewise, the input the user was last in, so the login form filled is theirs.
  var keefastFocusTarget: { element?: HTMLInputElement; watching: boolean } | undefined;
}

/**
 * Watches which input the user goes into, inside web components' open shadow roots too, so
 * the login form filled is the one they were in, though they have clicked elsewhere since.
 */
export function watchFocusTarget(document: Document): void {
  const state = (globalThis.keefastFocusTarget ??= { watching: false });
  if (state.watching) return;
  state.watching = true;
  document.addEventListener(
    "focusin",
    (event) => {
      if (!event.isTrusted) return;
      const target = event.composedPath()[0];
      if (isInput(target)) state.element = target;
    },
    true,
  );
}

/** The input the user is in, or else the one they were last in, while it is on the page. */
export function focusTarget(
  document: Document,
  remembered: HTMLInputElement | undefined = globalThis.keefastFocusTarget?.element,
): HTMLInputElement | undefined {
  const active = deepActiveElement(document);
  if (isInput(active)) return active;
  return remembered?.isConnected ? remembered : undefined;
}

/**
 * Watches trusted `contextmenu` events on `document` so the exact `<input>` the user
 * right-clicked is remembered even if the browser did not focus it.
 */
export function watchContextTarget(document: Document): void {
  const state = (globalThis.keefastContextTarget ??= { watching: false });
  if (state.watching) return;
  state.watching = true;
  document.addEventListener(
    "contextmenu",
    (event) => {
      if (!event.isTrusted) return;
      const view = document.defaultView;
      if (view && event.target instanceof view.HTMLInputElement) {
        state.element = event.target;
      } else {
        state.element = undefined;
      }
    },
    true,
  );
}

/** The last right-clicked input if still fillable, or else the focused fillable input. */
export function captureContextTarget(
  document: Document,
  remembered: HTMLInputElement | undefined = globalThis.keefastContextTarget?.element,
): HTMLInputElement | undefined {
  if (remembered?.isConnected && fillable(remembered)) return remembered;
  const view = document.defaultView;
  const active = document.activeElement;
  if (view && active instanceof view.HTMLInputElement && fillable(active)) return active;
  return undefined;
}

function usableTarget(
  target: HTMLInputElement | undefined,
  types: ReadonlySet<string>,
): target is HTMLInputElement {
  return target !== undefined && target.isConnected && fillable(target) && types.has(target.type);
}

/** Fills only the username, into `target` when usable or else the detected username field. */
export function fillUsernameOnly(
  document: Document,
  origin: string,
  username: string,
  target?: HTMLInputElement,
): boolean {
  if (document.location.origin !== origin) return false;
  const field = usableTarget(target, USERNAME_TARGET_TYPES)
    ? target
    : findLoginFields(document, target)?.username;
  if (!field) return false;
  setValue(field, username);
  return true;
}

/** Fills only the password, into `target` when usable or else the detected password field. */
export function fillPasswordOnly(
  document: Document,
  origin: string,
  password: string,
  target?: HTMLInputElement,
): boolean {
  if (document.location.origin !== origin) return false;
  const field = usableTarget(target, PASSWORD_TARGET_TYPES)
    ? target
    : findLoginFields(document, target)?.password;
  if (!field) return false;
  setValue(field, password);
  return true;
}

/**
 * Fills a TOTP code into the right-clicked element when usable, or across a split-digit OTP
 * group when `target` is one of its boxes, or else the page's detected TOTP field.
 */
export function fillTotpTargeted(
  document: Document,
  origin: string,
  code: string,
  target?: HTMLInputElement,
): boolean {
  if (document.location.origin !== origin) return false;
  const detected = findTotpFields(document);
  if (detected.length > 1 && target && detected.includes(target)) {
    return fillTotp(document, origin, code);
  }
  if (usableTarget(target, TOTP_TARGET_TYPES)) {
    setValue(target, code);
    return true;
  }
  return fillTotp(document, origin, code);
}

/**
 * Fills a generated password into detected new-password fields when `target` is absent or part
 * of them, or else directly into `target` when it is a fillable password/text input.
 */
export function fillNewPasswordTargeted(
  document: Document,
  origin: string,
  password: string,
  target?: HTMLInputElement,
): boolean {
  if (document.location.origin !== origin) return false;
  const detected = findNewPasswordFields(document);
  if (detected.length > 0 && (!target || detected.includes(target))) {
    return fillNewPassword(document, origin, password);
  }
  if (usableTarget(target, PASSWORD_TARGET_TYPES)) {
    setValue(target, password);
    return true;
  }
  return fillNewPassword(document, origin, password);
}
