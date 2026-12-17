// Injected into the page, or the frame with the login form, only when the user asks to fill it:
// from the popup, the shortcut, the command palette or keefast's icon in a field. From then on,
// until the page goes, it tells the extension the logins submitted there, as the Field icons
// script does in every page (ADR 0007), and frames the command palette when asked. The login
// form it fills is the one the user is in, or was last in.
import { browser } from "wxt/browser";
import { defineUnlistedScript } from "wxt/utils/define-unlisted-script";
import { watchSubmissionsOnce } from "../capture";
import {
  type Credentials,
  fillLogin,
  fillNewPassword,
  fillTotp,
  findLoginFields,
  pageFields,
} from "../forms";
import type { InspectedPage } from "../companion";
import type { PageMessage } from "../messages";
import { hostPalette } from "../palette-host";
import {
  type FillPart,
  captureContextTarget,
  fillNewPasswordTargeted,
  fillPasswordOnly,
  fillTotpTargeted,
  fillUsernameOnly,
  focusTarget,
  watchContextTarget,
  watchFocusTarget,
} from "../target-fill";

export interface PageApi {
  /** The page, or none if the extension doesn't fill pages like it. */
  inspect(): InspectedPage | undefined;
  /** Fills the login form, and the 2FA field with the TOTP code; says whether it filled any. */
  fill(origin: string, credentials: Credentials): boolean;
  /** Fills a generated password into the new password fields; says whether it did. */
  fillNewPassword(origin: string, password: string): boolean;
  /** Snapshots the right-clicked or focused input so it survives opening the Command palette. */
  captureTarget(): void;
  /** Fills one field into the captured/right-clicked input or detected field. */
  fillPart(origin: string, part: Exclude<FillPart, "login">, value: string): boolean;
  /** Fills a generated password into detected new-password fields or the captured input. */
  fillNewPasswordTargeted(origin: string, password: string): boolean;
}

declare global {
  // In the extension's isolated world: the page's own scripts can't see it.
  var keefast: PageApi | undefined;
}

/**
 * Whether the user just did this: the page's own scripts can submit forms and send events
 * too, to get a password of their choosing offered as an Entry's.
 */
function byUser(event: Event): boolean {
  return event.isTrusted && navigator.userActivation.isActive;
}

/** Tells the extension what the user submitted. */
function send(submission: PageMessage): void {
  // The extension may be gone, reloaded or updated, meanwhile.
  browser.runtime.sendMessage(submission).catch(() => {});
}

/** The right-clicked or focused input captured for a pending context menu fill. */
let pendingTarget: HTMLInputElement | undefined;

const pageApi: PageApi = {
  inspect() {
    if (location.protocol !== "https:" && location.protocol !== "http:") return undefined;
    const near = focusTarget(document);
    return {
      url: location.href,
      origin: location.origin,
      submitUrl: findLoginFields(document, near)?.submitUrl,
      fields: pageFields(document, near),
    };
  },
  fill(origin, credentials) {
    const login = fillLogin(document, origin, credentials, focusTarget(document));
    const totp = credentials.totp !== undefined && fillTotp(document, origin, credentials.totp);
    return login || totp;
  },
  fillNewPassword(origin, password) {
    return fillNewPassword(document, origin, password);
  },
  captureTarget() {
    pendingTarget = captureContextTarget(document);
  },
  fillPart(origin, part, value) {
    const target = pendingTarget ?? captureContextTarget(document);
    pendingTarget = undefined;
    switch (part) {
      case "username":
        return fillUsernameOnly(document, origin, value, target);
      case "password":
        return fillPasswordOnly(document, origin, value, target);
      case "totp":
        return fillTotpTargeted(document, origin, value, target);
    }
  },
  fillNewPasswordTargeted(origin, password) {
    const target = pendingTarget ?? captureContextTarget(document);
    pendingTarget = undefined;
    return fillNewPasswordTargeted(document, origin, password, target);
  },
};

export default defineUnlistedScript(() => {
  // Injected again on every fill: the page keeps one watcher.
  watchSubmissionsOnce(window, send, byUser);
  watchContextTarget(document);
  watchFocusTarget(document);
  // The palette opens over the page, never in a frame.
  if (window === window.top) hostPalette();
  globalThis.keefast = pageApi;
});
