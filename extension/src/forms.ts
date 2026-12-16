// Finding a page's login form, 2FA field and new password fields, and filling them. This runs
// in the page, injected only when the user asks to fill (the popup or the shortcut), or with the
// Field icons on (ADR 0007): nothing is filled on page load. Fields in open shadow roots count,
// as web components put sign-in forms there; closed ones can't be reached. The login form filled
// is the one the user is in, when they are in one. Payment forms are found and filled in
// ./payment.ts.
import { findPaymentFields, isPaymentMarked } from "./payment";

/** What fills a login form: an Entry's username and password, and its TOTP code. */
export interface Credentials {
  username: string;
  password: string;
  /** The current code of the Entry's TOTP, for a 2FA field. */
  totp?: string;
}

/** The smallest a field can be, in pixels each way, for the user to see it. */
const MIN_VISIBLE_SIZE = 4;

/** A page's login fields. A sign-in split over steps may have only one of them. */
export interface LoginFields {
  username?: HTMLInputElement;
  password?: HTMLInputElement;
  /** Where the form submits to, when it is in a form. */
  submitUrl?: string;
}

/** What a page has for the extension to fill. */
export interface PageFields {
  /** A login form, or one step of it: a username or a password field. */
  login: boolean;
  /** A password field in the login form, as opposed to a lone username or email field. */
  password?: boolean;
  /** A field for a TOTP code, as a 2FA step of a sign-in has. */
  totp: boolean;
  /** Fields for a new password, as sign-up and password change forms have. */
  newPassword: boolean;
  /** A payment form's fields, which a Card fills. */
  payment: boolean;
}

export const TEXT_TYPES = new Set(["text", "email", "tel"]);
const USERNAME_HINT = /user|login|e-?mail|identifier|account/i;

const TOTP_TYPES = new Set(["text", "tel", "number"]);
/** What only a 2FA code field is labelled. */
const TOTP_HINT =
  /totp|\botp|one.?time|2fa|two.?factor|mfa|authenticat|verification.?code|security.?code/i;
/** What a 2FA code field may be labelled, among other fields as short and numeric. */
const CODE_HINT = /code|token|\bpin\b/i;
/** What other code fields are labelled. */
const NOT_TOTP_HINT =
  /promo|coupon|voucher|gift|discount|referral|invit|postal|post.?code|zip|country|area|captcha/i;
/** What a form asking for a code split over digit fields says, around the fields. */
const CODE_CONTEXT = /code|verif|2fa|two.?factor|authenticat|one.?time|\botp/i;
/** How many digits a TOTP code has, at fewest and at most. */
const TOTP_DIGITS = { min: 6, max: 8 };

/** What a new password's field, or its confirmation's, is labelled. */
const NEW_PASSWORD_HINT = /new|confirm|repeat|retype|again|sign.?up|regist|create/i;

/** Whether a page is a sign-in's 2FA step: it asks for a TOTP code alone. */
export function isTwoFactorStep({ login, totp }: PageFields): boolean {
  return totp && !login;
}

/**
 * Whether the shortcut should open the Card Command palette rather than fill a login: the page
 * has payment fields and neither a 2FA field nor a password field (an email field on a guest
 * checkout is not a sign-in form).
 */
export function isPaymentShortcut({ password, totp, payment }: PageFields): boolean {
  return payment && !password && !totp;
}

/** What the page has for the extension to fill. */
export function pageFields(document: Document, near?: Element | null): PageFields {
  const login = findLoginFields(document, near);
  return {
    login: login !== undefined,
    password: login?.password !== undefined,
    totp: findTotpFields(document).length > 0,
    newPassword: findNewPasswordFields(document).length > 0,
    payment: findPaymentFields(document).length > 0,
  };
}

/** How a username field alone, as a sign-in's first step has, shows it is one: best first. */
function usernameRank(input: HTMLInputElement): number | undefined {
  if (hasAutocomplete(input, "username")) return 0;
  if (input.type === "email") return 1;
  if (USERNAME_HINT.test(`${input.name} ${input.id}`)) return 2;
  return undefined;
}

/**
 * The page's login forms the user could see: each form with a password, its username before
 * it; or else, with no password anywhere, the field most like a sign-in's first step. A form
 * whose passwords are all new passwords is a sign-up's, not a login.
 */
export function findLoginForms(document: Document): LoginFields[] {
  const inputs = deepInputs(document).filter(fillable);
  const allPasswords = inputs.filter((input) => input.type === "password" && !isTotpField(input));
  const passwords = allPasswords.filter((input) => !hasAutocomplete(input, "new-password"));
  const textInputs = inputs.filter(
    (input) => TEXT_TYPES.has(input.type) && !isTotpField(input) && !isPaymentMarked(input),
  );

  if (passwords.length > 0) {
    const forms = [...new Set(passwords.map((input) => input.form))];
    const found = forms.map((form) => {
      const inForm = passwords.filter((input) => input.form === form);
      const password =
        inForm.find((input) => hasAutocomplete(input, "current-password")) ?? inForm[0]!;
      // The username is in the password's form (or, outside forms, among the fields outside
      // forms), before the password.
      const before = textInputs.filter(
        (input) => input.form === form && precedes(input, password),
      );
      const username =
        before.find((input) => hasAutocomplete(input, "username")) ?? before[before.length - 1];
      return withSubmitUrl({ username, password });
    });
    // A form marked as signing in comes first.
    const marked = found.findIndex(({ password }) =>
      hasAutocomplete(password!, "current-password"),
    );
    if (marked > 0) found.unshift(...found.splice(marked, 1));
    return found;
  }

  // A sign-in's first step, in a form without a password: not a sign-up's email field.
  const forms = new Set(allPasswords.map((input) => input.form));
  let best: { input: HTMLInputElement; rank: number } | undefined;
  for (const input of textInputs) {
    if (forms.has(input.form)) continue;
    const rank = usernameRank(input);
    if (rank !== undefined && (!best || rank < best.rank)) best = { input, rank };
  }
  return best ? [withSubmitUrl({ username: best.input })] : [];
}

/**
 * The page's login fields, or none if it has no login form the user could see. With `near`, the
 * field the user is in or last clicked, its login form, or the first step it is the username of,
 * rather than the first form on the page.
 */
export function findLoginFields(
  document: Document,
  near?: Element | null,
): LoginFields | undefined {
  const forms = findLoginForms(document);
  const input = isInput(near) && fillable(near) ? near : undefined;
  if (input) {
    const mine = forms.find(
      ({ username, password }) =>
        username === input ||
        password === input ||
        (password !== undefined && password.form === input.form),
    );
    if (mine) return mine;
    // A sign-in's first step the user is in, though the page has another login form.
    const passwordInForm = deepInputs(document).some(
      (other) => other.type === "password" && other.form === input.form && fillable(other),
    );
    if (
      TEXT_TYPES.has(input.type) &&
      !passwordInForm &&
      !isTotpField(input) &&
      !isPaymentMarked(input) &&
      usernameRank(input) !== undefined
    ) {
      return withSubmitUrl({ username: input });
    }
  }
  return forms[0];
}

/**
 * Fills the page's login form with an Entry's credentials, if the page is still at `origin`,
 * the origin the Entry was asked for: the page may have navigated meanwhile. Says whether it
 * filled anything.
 */
export function fillLogin(
  document: Document,
  origin: string,
  { username, password }: Credentials,
  near?: Element | null,
): boolean {
  if (document.location.origin !== origin) {
    return false;
  }
  const fields = findLoginFields(document, near);
  if (!fields) {
    return false;
  }
  let filled = false;
  if (fields.username && username !== "") {
    setValue(fields.username, username);
    filled = true;
  }
  if (fields.password && password !== "") {
    setValue(fields.password, password);
    filled = true;
  }
  return filled;
}

/**
 * The page's field for a TOTP code: one field, or a field for each of the code's digits. None
 * when the page has none the user could see.
 */
export function findTotpFields(document: Document): HTMLInputElement[] {
  const inputs = deepInputs(document).filter(
    (input) => (TOTP_TYPES.has(input.type) || input.type === "password") && fillable(input),
  );
  const field = inputs.find(isTotpField);
  return field ? [field] : digitFields(inputs.filter((input) => TOTP_TYPES.has(input.type)));
}

/**
 * Fills a TOTP code into the page's 2FA field, if the page is still at `origin`, the origin
 * the code's Entry was asked for. Says whether it filled it.
 */
export function fillTotp(document: Document, origin: string, code: string): boolean {
  if (document.location.origin !== origin) return false;
  const fields = findTotpFields(document);
  if (fields.length === 0) return false;
  if (fields.length === 1) {
    setValue(fields[0]!, code);
  } else {
    if (fields.length !== code.length) return false;
    fields.forEach((field, index) => setValue(field, code[index]!));
  }
  return true;
}

/**
 * The page's fields for a new password and its confirmation: those marked as new passwords,
 * or else a form's password typed twice, after the current one on a password change. A lone
 * password field is a new password only when it is labelled one.
 */
export function findNewPasswordFields(document: Document): HTMLInputElement[] {
  const passwords = deepInputs(document).filter(
    (input) => input.type === "password" && !isTotpField(input) && fillable(input),
  );
  const marked = passwords.filter((input) => hasAutocomplete(input, "new-password"));
  if (marked.length > 0) return marked;
  const forms = new Set(passwords.map((input) => input.form));
  for (const form of forms) {
    const fields = passwords.filter((input) => input.form === form);
    const unmarked = fields.filter((input) => !hasAutocomplete(input, "current-password"));
    let fresh: HTMLInputElement[];
    if (unmarked.length < fields.length || fields.length === 2) {
      fresh = unmarked;
    } else if (fields.length > 2) {
      fresh = fields.slice(1);
    } else {
      fresh = fields.filter((input) => NEW_PASSWORD_HINT.test(labels(input)));
    }
    if (fresh.length > 0) return fresh;
  }
  return [];
}

/**
 * Fills a generated password into the page's new password fields, if the page is still at
 * `origin`, the origin it was made for. Says whether it filled them.
 */
export function fillNewPassword(document: Document, origin: string, password: string): boolean {
  if (document.location.origin !== origin) return false;
  const fields = findNewPasswordFields(document);
  fields.forEach((field) => setValue(field, password));
  return fields.length > 0;
}

/** Whether a field is for a 2FA code, by how it is marked or labelled. */
function isTotpField(input: HTMLInputElement): boolean {
  if (
    (TOTP_TYPES.has(input.type) || input.type === "password") &&
    hasAutocomplete(input, "one-time-code")
  ) {
    return true;
  }
  if (!TOTP_TYPES.has(input.type)) return false;
  const label = labels(input);
  if (NOT_TOTP_HINT.test(label)) return false;
  if (TOTP_HINT.test(label)) return true;
  const short = input.maxLength >= TOTP_DIGITS.min && input.maxLength <= TOTP_DIGITS.max;
  return CODE_HINT.test(label) && (short || input.inputMode === "numeric");
}

/**
 * The first run of single-character fields side by side, one for each digit of a TOTP code,
 * in a form that says it asks for a code: split card numbers and PINs look alike.
 */
function digitFields(inputs: HTMLInputElement[]): HTMLInputElement[] {
  let run: HTMLInputElement[] = [];
  for (const input of [...inputs, undefined]) {
    if (input?.maxLength === 1 && (run.length === 0 || besideEachOther(run[0]!, input))) {
      run.push(input);
      continue;
    }
    if (run.length >= TOTP_DIGITS.min && run.length <= TOTP_DIGITS.max && asksForCode(run)) {
      return run;
    }
    run = input?.maxLength === 1 ? [input] : [];
  }
  return [];
}

const DIGIT_BOUNDARY = "header, footer, nav, aside, input, select, textarea, button";
const HEADING_OR_LABEL = /^H[1-6]$|^LABEL$|^LEGEND$/;

/**
 * Whether the form of a digit run, or else its page, says it asks for a code, and nothing near
 * the fields says they are for another code: a country picker or a gift card elsewhere on the
 * page doesn't count.
 */
function asksForCode(run: HTMLInputElement[]): boolean {
  const first = run[0]!;
  const root = first.getRootNode();
  const scope = first.form ?? (isShadowRoot(root) ? root : first.ownerDocument.body);
  const scopeText = scope.textContent ?? "";
  const near = nearCodeText(run);
  return CODE_CONTEXT.test(`${scopeText} ${near}`) && !NOT_TOTP_HINT.test(near);
}

/** The text near a run of digit fields: their labels, their ARIA text, and the prompt before. */
function nearCodeText(run: HTMLInputElement[]): string {
  const parts = run.map((input) => `${labels(input)} ${ariaText(input)}`);
  const box = digitBox(run[0]!);
  if (box) {
    parts.push(ariaText(box));
    let child: Node = run[0]!;
    while (child.parentElement && child.parentElement !== box) {
      child = child.parentElement;
    }
    // The prompt is beside the fields in their box, or else beside a box holding it.
    let prompt = precedingPromptText(child);
    for (
      let container: HTMLElement | null = box;
      !prompt &&
      container &&
      container !== run[0]!.form &&
      container !== container.ownerDocument.body;
      container = container.parentElement
    ) {
      prompt = precedingPromptText(container);
    }
    if (prompt) parts.push(prompt);
  }
  return parts.join(" ");
}

/** What an element's ARIA attributes say it is, and what describes it. */
function ariaText(element: Element): string {
  const parts: string[] = [];
  const label = element.getAttribute("aria-label");
  if (label) parts.push(label);
  // Ids name elements in the field's own tree, which may be a shadow root.
  const root = element.getRootNode() as Document | ShadowRoot;
  for (const attr of ["aria-labelledby", "aria-describedby"]) {
    for (const id of (element.getAttribute(attr) ?? "").split(/\s+/).filter(Boolean)) {
      const ref = root.getElementById?.(id)?.textContent;
      if (ref) parts.push(ref);
    }
  }
  return parts.join(" ");
}

/** Whether a node is or holds another control or a landmark: text beyond it isn't the fields'. */
function isBoundary(node: Node): boolean {
  if (node.nodeType !== Node.ELEMENT_NODE) return false;
  const element = node as Element;
  return element.matches(DIGIT_BOUNDARY) || element.querySelector(DIGIT_BOUNDARY) !== null;
}

/**
 * The prompt just before `target` in its parent, and the heading or label just before that,
 * stopping at other controls and at landmarks.
 */
function precedingPromptText(target: Node): string {
  const parts: string[] = [];
  let hasText = false;
  for (let prev = target.previousSibling; prev; prev = prev.previousSibling) {
    if (isBoundary(prev)) break;
    const text = prev.textContent?.trim() ?? "";
    if (!text) continue;
    if (hasText) {
      if (prev.nodeType === Node.ELEMENT_NODE && HEADING_OR_LABEL.test((prev as Element).tagName)) {
        parts.push(text);
      }
      break;
    }
    parts.push(text);
    hasText = true;
  }
  return parts.join(" ");
}

/** The container holding a digit field, or its parent when each digit sits alone in one. */
function digitBox(input: HTMLInputElement): HTMLElement | null {
  const parent = input.parentElement;
  return parent?.querySelectorAll("input").length === 1 ? parent.parentElement : parent;
}

/** Whether two fields are in the same box, alone in boxes of their own or not. */
function besideEachOther(a: HTMLInputElement, b: HTMLInputElement): boolean {
  return digitBox(a) === digitBox(b);
}

/** What a field is named and labelled, for telling what it is for. */
export function labels(input: HTMLInputElement | HTMLSelectElement): string {
  return [
    input.name,
    input.id,
    input.getAttribute("placeholder"),
    input.getAttribute("aria-label"),
    ...Array.from(input.labels ?? [], (label) => label.textContent),
  ].join(" ");
}

function withSubmitUrl(fields: LoginFields): LoginFields {
  const form = (fields.password ?? fields.username)?.form;
  return form ? { ...fields, submitUrl: form.action } : fields;
}

/**
 * Whether `input`'s `autocomplete` attribute has the token `token`, among others such as a
 * `section-*` prefix or `webauthn`, as passkey sign-ins mark their username field.
 */
export function hasAutocomplete(input: HTMLInputElement, token: string): boolean {
  return (input.getAttribute("autocomplete") ?? "")
    .toLowerCase()
    .split(/\s+/)
    .includes(token);
}

/**
 * Whether `a` comes before `b` on the page, as the user sees it: a shadow root's contents are
 * where its host is.
 */
export function precedes(a: Node, b: Node): boolean {
  if (a.getRootNode() !== b.getRootNode()) {
    // The nodes, then the hosts of the shadow roots they are in, outwards.
    const outwards = (node: Node) => {
      const chain = [node];
      for (let root = node.getRootNode(); isShadowRoot(root); root = root.host.getRootNode()) {
        chain.push(root.host);
      }
      return chain;
    };
    const ours = outwards(a);
    const theirs = outwards(b);
    for (const x of ours) {
      for (const y of theirs) {
        if (x.getRootNode() !== y.getRootNode()) continue;
        // One is the host of the other's shadow root: the host comes first.
        if (x === y) return x === a;
        return (x.compareDocumentPosition(y) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
      }
    }
    return false;
  }
  return (a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0;
}

/** How many open shadow roots a page is searched in, at most: a huge page must not stall it. */
export const MAX_SHADOW_ROOTS = 200;
/** How deeply nested shadow roots are searched. */
const MAX_SHADOW_DEPTH = 8;

export function isShadowRoot(node: Node | null | undefined): node is ShadowRoot {
  return node?.nodeType === Node.DOCUMENT_FRAGMENT_NODE && "host" in node;
}

/**
 * The open shadow roots in a document, nested ones too, at most {@link MAX_SHADOW_ROOTS} of them
 * and {@link MAX_SHADOW_DEPTH} deep.
 */
export function openShadowRoots(document: Document): ShadowRoot[] {
  const roots: ShadowRoot[] = [];
  const visit = (scope: Document | ShadowRoot, depth: number) => {
    if (depth > MAX_SHADOW_DEPTH) return;
    for (const element of Array.from(scope.querySelectorAll("*"))) {
      if (roots.length >= MAX_SHADOW_ROOTS) return;
      const root = element.shadowRoot;
      if (root) {
        roots.push(root);
        visit(root, depth + 1);
      }
    }
  };
  visit(document, 1);
  return roots;
}

/**
 * The elements matching `selector` in a document and in its open shadow roots, in the order the
 * user sees them.
 */
export function deepQueryAll<E extends Element = Element>(
  document: Document,
  selector: string,
): E[] {
  const found = Array.from(document.querySelectorAll<E>(selector));
  const roots = openShadowRoots(document);
  if (roots.length === 0) return found;
  for (const root of roots) found.push(...Array.from(root.querySelectorAll<E>(selector)));
  return found.sort((a, b) => (a === b ? 0 : precedes(a, b) ? -1 : 1));
}

/** Every input in a document and its open shadow roots, in the order the user sees them. */
export function deepInputs(document: Document): HTMLInputElement[] {
  return deepQueryAll<HTMLInputElement>(document, "input");
}

/** The element that has focus, inside open shadow roots too. */
export function deepActiveElement(document: Document): Element | null {
  let active = document.activeElement;
  while (active?.shadowRoot?.activeElement) active = active.shadowRoot.activeElement;
  return active;
}

/** Whether `node` is an input, from whichever window. */
export function isInput(node: unknown): node is HTMLInputElement {
  return (
    typeof node === "object" &&
    node !== null &&
    (node as Node).nodeType === Node.ELEMENT_NODE &&
    (node as Element).localName === "input"
  );
}

/** The element `element` is in: its parent, or the host of the shadow root it tops. */
export function composedParent(element: Element): Element | null {
  if (element.parentElement) return element.parentElement;
  const root = element.parentNode;
  return isShadowRoot(root) ? root.host : null;
}

/** Whether the user could see and type into the field: a page may hide fields to harvest. */
export function fillable(input: HTMLInputElement): boolean {
  return !input.disabled && !input.readOnly && shown(input);
}

/** Whether the user could see the field. */
export function shown(input: HTMLInputElement | HTMLSelectElement): boolean {
  if (input.hidden) {
    return false;
  }
  const view = input.ownerDocument.defaultView;
  for (let element: Element | null = input; element; element = composedParent(element)) {
    const style = view?.getComputedStyle(element);
    if (style?.display === "none" || style?.opacity === "0") {
      return false;
    }
  }
  if (view?.getComputedStyle(input).visibility === "hidden") {
    return false;
  }
  // A shown field has a box, unless the page isn't laid out (as in tests).
  const box = input.getClientRects()[0];
  if (!box) {
    return true;
  }
  const scrollX = view?.scrollX ?? 0;
  const scrollY = view?.scrollY ?? 0;
  return (
    box.width >= MIN_VISIBLE_SIZE &&
    box.height >= MIN_VISIBLE_SIZE &&
    box.right + scrollX > 0 &&
    box.bottom + scrollY > 0
  );
}

/** Sets a field's value as typing would, so the page's scripts see the change. */
export function setValue(input: HTMLInputElement, value: string): void {
  input.focus();
  // Through the prototype's setter: frameworks such as React shadow `value` on the element.
  const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set;
  if (setter) {
    setter.call(input, value);
  } else {
    input.value = value;
  }
  // As typing's does, it leaves a shadow root for the web component's listeners outside it.
  input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  input.dispatchEvent(new Event("change", { bubbles: true }));
}
