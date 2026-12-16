// keefast's icon in sign-in fields, as KeePassXC-Browser shows its own: the logo in a login's
// username field and a 2FA code field, a key in password fields, and the logo in a payment
// form's fields (ADR 0010). Clicking it fills the site's only Entry, or opens the command
// palette, which a payment field's always opens, to pick a Card; when keefast isn't ready, a tooltip says why, and
// offers to connect the browser when it isn't paired, to try again, and to open keefast when it
// is locked, carrying on by itself once keefast unlocks. The icons show nothing secret, and are
// drawn in a closed shadow root over the page, which they leave as it is (ADR 0007). An icon
// keeps clear of the site's own icons at the field's end, sits at its start in a right-to-left
// field, and hides where the field is scrolled out of its box or under a sticky header; with
// the user's setting, it shows only while the user is in its field.
import {
  composedParent,
  deepActiveElement,
  findLoginForms,
  findNewPasswordFields,
  findTotpFields,
  shown,
} from "./forms";
import { findPaymentFields } from "./payment";
import type { FieldClickAnswer, FieldKind } from "./messages";
import type { FailureReason, Status } from "./keefast";

/** A field keefast shows its icon in. */
export interface MarkedField {
  input: HTMLInputElement;
  kind: FieldKind;
  icon: "logo" | "key";
}

/** The smallest a field can be, in pixels each way, to have room for the icon. */
const MIN_FIELD = { width: 60, height: 16 };
const ICON_SIZE = 20;
/** How far the icon sits from the field's end, or from the site's own icons there. */
const ICON_INSET = 8;
/** How far from a field's end the site's own icons, such as a show-password button, may be. */
const SITE_ICONS_REACH = 56;
/** How many of the elements around a field are looked at for the site's own icons. */
const MAX_SITE_ICON_CANDIDATES = 24;
/** How long the page may keep changing before the fields are looked for again. */
const RESCAN_DELAY_MS = 250;

/**
 * The fields to show keefast's icon in: each login form's username and password, a 2FA code
 * field (the first, when split over digit fields), new password fields, which the icon offers a
 * generated password for, and a payment form's text fields. With `inFrame`, as in a page's
 * frames, not new password fields: a frame signs in or takes a Card, and the generator is
 * the page's.
 */
export function fieldsToMark(document: Document, { inFrame = false } = {}): MarkedField[] {
  const marked = new Map<HTMLInputElement, MarkedField>();
  const view = document.defaultView;
  const payment = findPaymentFields(document).flatMap(({ element }) =>
    // A select has no room for the icon.
    view && element instanceof view.HTMLInputElement ? [element] : [],
  );
  const markPayment = () => {
    // Over any other kind a field was taken for, such as a cardholder's name for a username.
    for (const input of payment) marked.set(input, { input, kind: "payment", icon: "logo" });
  };
  // Every login form: the user may sign in with any, and the one clicked in is filled.
  for (const login of findLoginForms(document)) {
    if (login.username)
      marked.set(login.username, { input: login.username, kind: "login", icon: "logo" });
    if (login.password)
      marked.set(login.password, { input: login.password, kind: "login", icon: "key" });
  }
  const [totp] = findTotpFields(document);
  if (totp) marked.set(totp, { input: totp, kind: "totp", icon: "logo" });
  if (!inFrame) {
    for (const input of findNewPasswordFields(document)) {
      marked.set(input, { input, kind: "new-password", icon: "key" });
    }
  }
  markPayment();
  return [...marked.values()].filter(({ input }) => roomy(input));
}

/**
 * Where the icon goes in a field whose box is `box`: by its end, before the site's own icons
 * there, such as a show-password button laid over the field, or before the padding the site
 * keeps for an icon drawn as the field's background; at its start in a right-to-left field.
 */
export function iconPlace(input: HTMLInputElement, box: DOMRect): { left: number; top: number } {
  const style = input.ownerDocument.defaultView?.getComputedStyle(input);
  const rtl = style?.direction === "rtl";
  const top = box.top + (box.height - ICON_SIZE) / 2;
  let end = rtl ? box.left : box.right;
  const icons = siteIconsAtEnd(input, box, rtl);
  if (icons.length > 0) {
    end = rtl
      ? Math.max(...icons.map((icon) => icon.right))
      : Math.min(...icons.map((icon) => icon.left));
  } else if (style && style.backgroundImage !== "" && style.backgroundImage !== "none") {
    const padding = parseFloat(rtl ? style.paddingLeft : style.paddingRight) || 0;
    if (padding >= ICON_SIZE) end = rtl ? box.left + padding : box.right - padding;
  }
  return { left: rtl ? end + ICON_INSET : end - ICON_SIZE - ICON_INSET, top };
}

/**
 * The boxes of the site's own icons laid over a field's end: elements beside it, or around it in
 * its parent, that the user could see, across the middle of the field and within
 * {@link SITE_ICONS_REACH} of its end.
 */
function siteIconsAtEnd(input: HTMLInputElement, box: DOMRect, rtl: boolean): DOMRect[] {
  const parent = composedParent(input);
  if (!parent) return [];
  const middle = box.top + box.height / 2;
  const view = input.ownerDocument.defaultView;
  const candidates = Array.from(
    parent.querySelectorAll("button, [role=button], svg, img, i, span, a, div"),
  )
    .filter((element) => element !== input && !element.contains(input))
    .slice(0, MAX_SITE_ICON_CANDIDATES);
  const found: DOMRect[] = [];
  for (const element of candidates) {
    const rect = element.getBoundingClientRect();
    if (rect.width === 0 || rect.height === 0) continue;
    if (rect.width > SITE_ICONS_REACH || rect.top > middle || rect.bottom < middle) continue;
    const near = rtl
      ? rect.left < box.left + SITE_ICONS_REACH && rect.right > box.left
      : rect.right > box.right - SITE_ICONS_REACH && rect.left < box.right;
    if (!near) continue;
    const style = view?.getComputedStyle(element);
    if (style?.visibility === "hidden" || style?.display === "none") continue;
    found.push(rect);
  }
  return found;
}

/**
 * Whether the icon at `left`, `top` would show where its field doesn't: outside a box the field
 * is scrolled in that cuts off what overflows it, or under something the page laid over the
 * field, such as a sticky header.
 */
export function iconHidden(input: HTMLInputElement, left: number, top: number): boolean {
  const x = left + ICON_SIZE / 2;
  const y = top + ICON_SIZE / 2;
  const view = input.ownerDocument.defaultView;
  for (let element = composedParent(input); element; element = composedParent(element)) {
    if (element === input.ownerDocument.documentElement || element === input.ownerDocument.body) {
      break;
    }
    const style = view?.getComputedStyle(element);
    const clips = [style?.overflowX, style?.overflowY, style?.overflow].some(
      (overflow) => overflow && overflow !== "visible",
    );
    if (!clips) continue;
    const clip = element.getBoundingClientRect();
    if (clip.width === 0 && clip.height === 0) continue;
    if (x < clip.left || x > clip.right || y < clip.top || y > clip.bottom) return true;
  }
  // What the user would click there, in the field's own tree.
  const root = input.getRootNode() as Document | ShadowRoot;
  const hit = typeof root.elementFromPoint === "function" ? root.elementFromPoint(x, y) : null;
  if (!hit || hit === input || hit.localName === "keefast-fields") return false;
  // The field's own box, label or the site's icons beside it are its own; anything else is over it.
  const parent = composedParent(input);
  return !(hit.contains(input) || (parent?.contains(hit) ?? false));
}

/** Whether a field has room for the icon. Unless the page isn't laid out (as in tests). */
function roomy(input: HTMLInputElement): boolean {
  const box = input.getClientRects()[0];
  return !box || (box.width >= MIN_FIELD.width && box.height >= MIN_FIELD.height);
}

const TITLES: Record<FieldKind, string> = {
  login: "Fill with keefast (Shift+click to choose)",
  totp: "Fill the code with keefast (Shift+click to choose)",
  "new-password": "Generate a password with keefast",
  payment: "Fill a card with keefast",
};

/** The slanted keyhole of keefast's logo, as one colour. */
const LOGO_GLYPH = `<svg viewBox="3 9 48 46" aria-hidden="true"><g transform="skewX(-12) translate(7 0)" fill="currentColor"><circle cx="34" cy="25" r="10"/><path d="M29 30h10l3 20H26z"/></g><path d="M10 22h9M7 31h10M10 40h7" stroke="currentColor" stroke-width="3.5" stroke-linecap="round"/></svg>`;
const KEY_GLYPH = `<svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="8" cy="15" r="4"/><path d="m10.85 12.15 8.65-8.65M18 5l2 2M15 8l2 2"/></svg>`;

const STYLE = `
:host { all: initial; }
button.icon {
  all: unset;
  position: fixed;
  box-sizing: border-box;
  width: ${ICON_SIZE}px;
  height: ${ICON_SIZE}px;
  padding: 1px;
  border-radius: 4px;
  color: #8a8f98;
  cursor: pointer;
  pointer-events: auto;
  transition: color 120ms ease-out, transform 120ms ease-out, opacity 120ms ease-out;
}
button.icon:hover, button.icon:focus-visible { color: #c026d3; }
button.icon:focus-visible { outline: 2px solid #c026d3; outline-offset: 1px; }
button.icon:active { transform: scale(0.92); }
button.icon[aria-busy="true"] { opacity: 0.5; cursor: progress; }
button.icon svg { display: block; width: 100%; height: 100%; }
.tooltip {
  position: fixed;
  box-sizing: border-box;
  max-width: 260px;
  padding: 10px 12px;
  border: 1px solid #e4e4e7;
  border-radius: 8px;
  background: #ffffff;
  color: #18181b;
  box-shadow: 0 4px 12px rgb(0 0 0 / 0.12);
  font: 13px/1.4 system-ui, -apple-system, "Segoe UI", sans-serif;
  pointer-events: auto;
  animation: in 140ms ease-out;
}
.tooltip p { margin: 0; }
.tooltip .title { font-weight: 600; }
.tooltip .detail { margin-top: 2px; color: #71717a; }
.tooltip button {
  all: unset;
  margin-top: 8px;
  padding: 5px 10px;
  border-radius: 6px;
  background: #c026d3;
  color: #ffffff;
  font-weight: 500;
  cursor: pointer;
}
.tooltip button:hover { background: #a21caf; }
.tooltip button:focus-visible { outline: 2px solid #c026d3; outline-offset: 2px; }
.tooltip button[disabled] { opacity: 0.6; cursor: progress; }
.tooltip .actions { display: flex; gap: 6px; margin-top: 8px; }
.tooltip .actions button { margin-top: 0; }
.tooltip button.secondary { background: #f4f4f5; color: #18181b; }
.tooltip button.secondary:hover { background: #e4e4e7; }
@media (prefers-color-scheme: dark) {
  .tooltip { background: #18181b; color: #fafafa; border-color: #27272a; }
  .tooltip .detail { color: #a1a1aa; }
  .tooltip button.secondary { background: #27272a; color: #fafafa; }
  .tooltip button.secondary:hover { background: #3f3f46; }
}
@keyframes in { from { opacity: 0; transform: translateY(-2px); } }
@media (prefers-reduced-motion: reduce) {
  button.icon, .tooltip { transition: none; animation: none; }
}
`;

/** What the icons ask of the service worker. */
export interface FieldHandlers {
  click(field: FieldKind, choose: boolean): Promise<FieldClickAnswer>;
  connect(): Promise<{ ok: true } | { ok: false; reason: FailureReason }>;
  /** Brings keefast's window to the front, for the user to unlock it there. */
  openApp(): Promise<{ ok: true } | { ok: false; reason: FailureReason }>;
}

type Unavailable = Exclude<Status, "paired"> | FailureReason;

/** What keefast not being ready means for the user, and what they can do. */
function explain(status: Unavailable): [title: string, detail?: string] {
  switch (status) {
    case "unpaired":
      return ["Pair this browser with keefast.", "You approve the Pairing in keefast."];
    case "not-running":
      return ["keefast isn't running.", "Start keefast and unlock it."];
    case "locked":
      return ["keefast is locked.", "Unlock it in keefast, and this carries on."];
    case "denied":
      return ["Turned down in keefast."];
    case "failed":
      return ["keefast can't fill this page right now.", "Try again."];
  }
}

export class FieldIcons {
  private host?: HTMLElement;
  private shadow?: ShadowRoot;
  private icons = new Map<HTMLInputElement, { button: HTMLButtonElement; field: MarkedField }>();
  private tooltip?: {
    element: HTMLElement;
    anchor: HTMLButtonElement;
    field: MarkedField;
    status: Unavailable;
    choose: boolean;
  };
  private observer?: MutationObserver;
  /** Moves the icons when their fields move or resize without the page changing. */
  private resizes?: ResizeObserver;
  private rescanTimer?: ReturnType<typeof setTimeout>;
  private frame?: number;

  constructor(
    private readonly document: Document,
    private readonly handlers: FieldHandlers,
    private readonly options: {
      /** Tests look inside; pages never can. */
      shadowMode?: ShadowRootMode;
      /** Whether the user did this: the page's own scripts can click too. */
      byUser?: (event: Event) => boolean;
      /** Marks no new password field, as in a page's frames. */
      inFrame?: boolean;
      /** Shows a field's icon only while the user is in the field. */
      onlyOnFocus?: boolean;
    } = {},
  ) {}

  private byUser(event: Event): boolean {
    return (this.options.byUser ?? ((event) => event.isTrusted))(event);
  }

  /** Shows the icons, and keeps them on the page's fields as it changes. */
  start(): void {
    if (this.host) return;
    const host = this.document.createElement("keefast-fields");
    host.style.cssText =
      "all: initial !important; position: fixed !important; inset: 0 !important; " +
      "pointer-events: none !important; z-index: 2147483646 !important;";
    this.shadow = host.attachShadow({ mode: this.options.shadowMode ?? "closed" });
    const style = this.document.createElement("style");
    style.textContent = STYLE;
    this.shadow.append(style);
    this.document.documentElement.append(host);
    this.host = host;
    const view = this.document.defaultView;
    if (view?.ResizeObserver) this.resizes = new view.ResizeObserver(this.reposition);
    this.scan();
    this.observer = new MutationObserver(() => this.rescanSoon());
    this.observer.observe(this.document, {
      childList: true,
      subtree: true,
      attributes: true,
      attributeFilter: ["type", "style", "class", "hidden", "disabled", "readonly"],
    });
    view?.addEventListener("scroll", this.reposition, { capture: true, passive: true });
    view?.addEventListener("resize", this.reposition, { passive: true });
    this.document.addEventListener("focusin", this.onFocusIn, true);
    this.document.addEventListener("focusout", this.reposition, true);
    this.document.addEventListener("pointerdown", this.onPointerDown, true);
    this.document.addEventListener("keydown", this.onKeyDown, true);
  }

  /** Removes the icons, for good: the user hid keefast on the site. */
  stop(): void {
    this.observer?.disconnect();
    this.resizes?.disconnect();
    clearTimeout(this.rescanTimer);
    const view = this.document.defaultView;
    if (this.frame !== undefined) view?.cancelAnimationFrame(this.frame);
    view?.removeEventListener("scroll", this.reposition, { capture: true });
    view?.removeEventListener("resize", this.reposition);
    this.document.removeEventListener("focusin", this.onFocusIn, true);
    this.document.removeEventListener("focusout", this.reposition, true);
    this.document.removeEventListener("pointerdown", this.onPointerDown, true);
    this.document.removeEventListener("keydown", this.onKeyDown, true);
    this.host?.remove();
    this.host = undefined;
    this.shadow = undefined;
    this.icons.clear();
    this.tooltip = undefined;
  }

  /** Puts the icons on the fields there are now, and takes them off fields gone. */
  scan(): void {
    const shadow = this.shadow;
    if (!shadow) return;
    const fields = fieldsToMark(this.document, { inFrame: this.options.inFrame });
    const current = new Set(fields.map(({ input }) => input));
    for (const [input, { button }] of this.icons) {
      if (!current.has(input)) {
        button.remove();
        this.icons.delete(input);
        this.resizes?.unobserve(input);
        if (this.tooltip?.anchor === button) this.closeTooltip();
      }
    }
    for (const field of fields) {
      const icon = this.icons.get(field.input);
      if (icon && icon.field.kind === field.kind && icon.field.icon === field.icon) continue;
      icon?.button.remove();
      const button = this.iconFor(field);
      shadow.append(button);
      this.icons.set(field.input, { button, field });
      this.resizes?.observe(field.input);
    }
    this.place();
  }

  private iconFor(field: MarkedField): HTMLButtonElement {
    const button = this.document.createElement("button");
    button.type = "button";
    button.className = "icon";
    button.title = TITLES[field.kind];
    button.setAttribute("aria-label", TITLES[field.kind]);
    button.innerHTML = field.icon === "logo" ? LOGO_GLYPH : KEY_GLYPH;
    // The field keeps focus, as clicking inside it would.
    button.addEventListener("mousedown", (event) => event.preventDefault());
    button.addEventListener("click", (event) => {
      if (this.byUser(event)) {
        const choose = event.shiftKey || event.altKey || event.ctrlKey || event.metaKey;
        void this.clicked(field, button, choose);
      }
    });
    return button;
  }

  private async clicked(
    field: MarkedField,
    button: HTMLButtonElement,
    choose = false,
  ): Promise<void> {
    if (button.getAttribute("aria-busy") === "true") return;
    this.closeTooltip();
    // As clicking into the field would: the palette gives focus back to it once closed.
    field.input.focus({ preventScroll: true });
    button.setAttribute("aria-busy", "true");
    try {
      const answer = await this.handlers.click(field.kind, choose);
      if (answer.kind === "unavailable") this.showTooltip(field, button, answer.status, choose);
    } catch {
      // The extension was updated or reloaded meanwhile: it no longer answers this page.
      this.showTooltip(field, button, "failed", choose);
    } finally {
      button.removeAttribute("aria-busy");
    }
  }

  private showTooltip(
    field: MarkedField,
    anchor: HTMLButtonElement,
    status: Unavailable,
    choose = false,
  ): void {
    this.closeTooltip();
    const element = this.document.createElement("div");
    element.className = "tooltip";
    element.setAttribute("role", "status");
    const [title, detail] = explain(status);
    const titleText = this.document.createElement("p");
    titleText.className = "title";
    titleText.textContent = title;
    element.append(titleText);
    if (detail) {
      const detailText = this.document.createElement("p");
      detailText.className = "detail";
      detailText.textContent = detail;
      element.append(detailText);
    }
    if (status === "unpaired") {
      const connect = this.document.createElement("button");
      connect.type = "button";
      connect.textContent = "Pair";
      connect.addEventListener("click", async (event) => {
        if (!this.byUser(event)) return;
        connect.disabled = true;
        connect.textContent = "Approve in keefast…";
        const paired = await this.handlers
          .connect()
          .catch(() => ({ ok: false, reason: "failed" }) as const);
        if (paired.ok) {
          // Carry on with what the user clicked the icon for.
          this.closeTooltip();
          void this.clicked(field, anchor, choose);
        } else {
          this.showTooltip(field, anchor, paired.reason, choose);
        }
      });
      element.append(connect);
    }
    if (status === "locked" || status === "not-running") {
      const actions = this.document.createElement("div");
      actions.className = "actions";
      if (status === "locked") actions.append(this.openAppButton(field, anchor, choose));
      const retry = this.document.createElement("button");
      retry.type = "button";
      retry.textContent = "Try again";
      if (status === "locked") retry.className = "secondary";
      retry.addEventListener("click", (event) => {
        if (!this.byUser(event)) return;
        this.closeTooltip();
        void this.clicked(field, anchor, choose);
      });
      actions.append(retry);
      element.append(actions);
    }
    this.shadow?.append(element);
    this.tooltip = { element, anchor, field, status, choose };
    this.placeTooltip();
  }

  /**
   * Open keefast: brings keefast's window to the front, from the Tray, for the user to unlock it
   * there. Only on the user's click; it never starts keefast (ADR 0001).
   */
  private openAppButton(
    field: MarkedField,
    anchor: HTMLButtonElement,
    choose: boolean,
  ): HTMLButtonElement {
    const open = this.document.createElement("button");
    open.type = "button";
    open.textContent = "Open keefast";
    open.addEventListener("click", async (event) => {
      if (!this.byUser(event)) return;
      open.disabled = true;
      const opened = await this.handlers
        .openApp()
        .catch(() => ({ ok: false, reason: "failed" }) as const);
      if (opened.ok) open.disabled = false;
      else this.showTooltip(field, anchor, opened.reason, choose);
    });
    return open;
  }

  /**
   * keefast unlocked: if the tooltip still says it is locked, does again what the user clicked
   * the icon for.
   */
  retryLocked(): void {
    const tooltip = this.tooltip;
    if (tooltip?.status !== "locked") return;
    this.closeTooltip();
    void this.clicked(tooltip.field, tooltip.anchor, tooltip.choose);
  }

  private closeTooltip(): void {
    this.tooltip?.element.remove();
    this.tooltip = undefined;
  }

  /**
   * Moves each icon to its field's end, and hides it while its field is hidden, scrolled out of
   * sight or covered, or, with `onlyOnFocus`, while the user is in another field.
   */
  private place(): void {
    const view = this.document.defaultView;
    const active = deepActiveElement(this.document);
    for (const [input, { button }] of this.icons) {
      const box = input.getBoundingClientRect();
      // A page that isn't laid out (as in tests) has no boxes to be in view.
      const laidOut = input.getClientRects().length > 0;
      const inView =
        !laidOut ||
        (box.bottom > 0 &&
          box.right > 0 &&
          box.top < (view?.innerHeight ?? Infinity) &&
          box.left < (view?.innerWidth ?? Infinity));
      const wanted =
        !this.options.onlyOnFocus || active === input || this.tooltip?.anchor === button;
      let visible = wanted && input.isConnected && shown(input) && inView;
      const { left, top } = iconPlace(input, box);
      if (visible && laidOut && iconHidden(input, left, top)) visible = false;
      button.style.display = visible ? "" : "none";
      if (!visible) continue;
      button.style.left = `${left}px`;
      button.style.top = `${top}px`;
    }
    this.placeTooltip();
  }

  private placeTooltip(): void {
    if (!this.tooltip) return;
    const { element, anchor } = this.tooltip;
    if (anchor.style.display === "none") return this.closeTooltip();
    const box = anchor.getBoundingClientRect();
    const width = this.document.defaultView?.innerWidth ?? Infinity;
    element.style.top = `${box.bottom + 8}px`;
    element.style.left = `${Math.max(8, Math.min(box.right - 260, width - 268))}px`;
  }

  private reposition = (): void => {
    const view = this.document.defaultView;
    if (!view || this.frame !== undefined) return;
    this.frame = view.requestAnimationFrame(() => {
      this.frame = undefined;
      this.place();
    });
  };

  private rescanSoon(): void {
    clearTimeout(this.rescanTimer);
    this.rescanTimer = setTimeout(() => this.scan(), RESCAN_DELAY_MS);
  }

  private onFocusIn = (event: Event): void => {
    // The field itself, in a web component's open shadow root too.
    const target = event.composedPath()[0];
    if (target instanceof HTMLInputElement && !this.icons.has(target)) this.scan();
    else if (this.options.onlyOnFocus) this.reposition();
  };

  private onPointerDown = (event: Event): void => {
    // A click outside keefast's icons and tooltip closes it. Seen from the page, a closed
    // shadow root's events come from its host.
    if (this.tooltip && this.host && !event.composedPath().includes(this.host)) {
      this.closeTooltip();
    }
  };

  private onKeyDown = (event: KeyboardEvent): void => {
    if (event.key === "Escape") this.closeTooltip();
  };
}
