// Reading the login a user submits in a page, to offer keefast to save it, and the username a
// sign-in's first step submits alone, for its next step's password. This runs in pages the user
// has asked the extension to fill, and, with the Field icons on (`<all_urls>`), in every page and
// frame (ADR 0007): either way it tells the extension nothing until the user submits.
import {
  TEXT_TYPES,
  deepInputs,
  hasAutocomplete,
  isInput,
  precedes,
  shown,
} from "./forms";

/**
 * What a scripted button that submits a login says, in the languages most sites are in: sign
 * in, sign up, next, continue, save and the like.
 */
const SUBMIT_LABEL = new RegExp(
  [
    // English
    "log\\s*-?\\s*[io]n|sign\\s*-?\\s*(in|up|on)|regist(er|r)|create|continue|next|submit|save|change|update|confirm|done|proceed|verify",
    // German, Dutch
    "anmelden|einloggen|weiter|fortfahren|speichern|bestätigen|ändern|inloggen|aanmelden|volgende|doorgaan|opslaan|bevestigen",
    // French
    "connexion|connecter|inscri|suivant|continuer|valider|enregistrer|confirmer",
    // Spanish, Portuguese, Italian
    "iniciar\\s+sesi[oó]n|entrar|acceder|siguiente|continuar|guardar|confirmar|pr[oó]ximo|avan[cç]ar|cadastr|salvar|accedi|avanti|continua|salva|conferma",
    // Polish, Russian, Turkish
    "zaloguj|dalej|войти|вход|далее|продолжить|зарегистр|сохранить|giriş|devam|ileri",
    // Japanese, Chinese, Korean
    "ログイン|サインイン|次へ|登録|登录|登入|下一步|注册|继续|로그인|다음|가입",
  ].join("|"),
  "iu",
);
/** What buttons that look like they submit, but don't, say: showing the password, going back. */
const NOT_SUBMIT_LABEL = new RegExp(
  [
    "show|hide|reveal|forgot|reset|cancel|back|close",
    "anzeigen|verbergen|ausblenden|vergessen|abbrechen|zurück|tonen|vergeten|annuleren|terug",
    "afficher|masquer|oubli|annuler|retour",
    "mostra|ocult|olvid|esquec|cancela|volver|voltar|nascondi|dimentica|annulla|indietro",
    "pokaż|ukryj|anuluj|wstecz|показать|скрыть|забыли|отмена|назад|göster|gizle|iptal|geri",
    "表示|非表示|忘れ|キャンセル|戻る|显示|隐藏|忘记|取消|返回|보기|숨기기|취소|뒤로",
  ].join("|"),
  "iu",
);

/** What a password field is named, when a show-password button has made it a text field. */
const PASSWORD_NAME = /passw(or)?d|pwd|passwort|kennwort|contrase[nñ]a|senha|mot.?de.?passe|пароль/iu;

/** What a sign-in's first step's username field is named. */
const USERNAME_HINT = /user|login|e-?mail|identifier|account/i;

/** Which fields were password fields when the user typed in them. */
export type SeenPasswords = WeakSet<HTMLInputElement>;

/** A login the user submitted: a sign-in, a sign-up, or a password change. */
export interface SubmittedLogin {
  /** Empty when the form had no username, as password change forms often don't. */
  username: string;
  /** The password to keep: the new one, on a sign-up or a password change. */
  password: string;
  /** On a password change, the password it replaces. */
  current?: string;
}

/** The inputs submitted with `scope`: a form's, or those outside forms, shadow roots' too. */
function inputsOf(scope: HTMLFormElement | Document): HTMLInputElement[] {
  return isForm(scope)
    ? Array.from(scope.elements).filter(isInput)
    : deepInputs(scope).filter((input) => !input.form);
}

function isForm(scope: HTMLFormElement | Document): scope is HTMLFormElement {
  return (scope as Node).nodeType === Node.ELEMENT_NODE;
}

/**
 * Whether a field holds a password: a password field, or one that was until the user showed
 * the password, as `seen` remembers or its marks and name say.
 */
function isPasswordField(input: HTMLInputElement, seen?: SeenPasswords): boolean {
  if (hasAutocomplete(input, "one-time-code")) return false;
  if (input.type === "password") return true;
  if (input.type !== "text") return false;
  return (
    seen?.has(input) === true ||
    hasAutocomplete(input, "current-password") ||
    hasAutocomplete(input, "new-password") ||
    PASSWORD_NAME.test(`${input.name} ${input.id}`)
  );
}

/**
 * The login submitted with `scope`: a form, or the page for fields outside any form. None
 * when no password was typed, or a new password was typed differently the second time. A
 * password the user showed before submitting, as a text field, counts: `seen` holds the fields
 * that were password fields when the user typed in them.
 */
export function submittedLogin(
  scope: HTMLFormElement | Document,
  seen?: SeenPasswords,
): SubmittedLogin | undefined {
  const inputs = inputsOf(scope);
  const passwordFields = inputs.filter((input) => isPasswordField(input, seen));
  const passwords = passwordFields.filter((input) => input.value !== "");
  const first = passwords[0];
  const typed = first && roles(passwords);
  if (!typed) {
    return undefined;
  }
  const username = usernameBefore(
    inputs.filter(
      (input) =>
        TEXT_TYPES.has(input.type) && input.value !== "" && !passwordFields.includes(input),
    ),
    first,
  );
  const { password, current } = typed;
  return current === undefined || current === password
    ? { username, password }
    : { username, password, current };
}

/**
 * The password to keep and the current one it replaces, from the typed password fields:
 * by their autocomplete marks, or else by their order (current, new, confirmation). None
 * when the new password and its confirmation differ, or two unmarked passwords do.
 */
function roles(
  passwords: HTMLInputElement[],
): { password: string; current?: string } | undefined {
  const marked = passwords.some(
    (input) => hasAutocomplete(input, "current-password") || hasAutocomplete(input, "new-password"),
  );
  let current: HTMLInputElement | undefined;
  let fresh: HTMLInputElement[];
  if (marked) {
    // Unmarked fields go by their place: before every new password, one is the current.
    const news = passwords.filter((input) => hasAutocomplete(input, "new-password"));
    current = passwords.find(
      (input) =>
        hasAutocomplete(input, "current-password") ||
        (!hasAutocomplete(input, "new-password") && news.every((news) => precedes(input, news))),
    );
    fresh = passwords.filter((input) => input !== current);
  } else if (passwords.length === 1) {
    fresh = passwords;
  } else if (passwords.length === 2) {
    // A sign-up's password typed twice. Typed differently, it may be a mistyped sign-up or a
    // change without confirmation: neither is safe to save.
    fresh = passwords;
  } else {
    [current, ...fresh] = passwords;
  }
  const password = fresh[0]?.value ?? current?.value;
  if (password === undefined || fresh.some((input) => input.value !== password)) {
    return undefined;
  }
  return { password, current: fresh.length > 0 ? current?.value : undefined };
}

/**
 * The username typed with the password: the field marked as the username, even hidden as on
 * password change forms, or else the last text field the user could see before the password.
 */
function usernameBefore(textInputs: HTMLInputElement[], password: HTMLInputElement): string {
  const marked = textInputs.find((input) => hasAutocomplete(input, "username"));
  const before = textInputs.filter((input) => shown(input) && precedes(input, password));
  return (marked ?? before[before.length - 1])?.value ?? "";
}

/**
 * The username a sign-in's first step submits with `scope`, alone, for its next step's password:
 * a field marked as the username, or an email or username field the user could see. None when
 * a password was typed with it, or there is none.
 */
export function submittedUsername(
  scope: HTMLFormElement | Document,
  seen?: SeenPasswords,
): string | undefined {
  const inputs = inputsOf(scope);
  if (inputs.some((input) => isPasswordField(input, seen) && input.value !== "")) return undefined;
  const typed = inputs.filter(
    (input) =>
      TEXT_TYPES.has(input.type) &&
      input.value.trim() !== "" &&
      !hasAutocomplete(input, "one-time-code") &&
      !isPasswordField(input, seen),
  );
  const field =
    typed.find((input) => hasAutocomplete(input, "username")) ??
    typed.find((input) => shown(input) && input.type === "email") ??
    typed.find((input) => shown(input) && USERNAME_HINT.test(`${input.name} ${input.id}`));
  return field?.value.trim();
}

/**
 * Whether the browser will refuse to submit `scope` for a field the page asks to be filled in
 * otherwise, as a required field left empty or an email address without an `@`: no login was
 * submitted then. Read from the fields' validity, without making the browser report it. A
 * button the page handles in script, rather than a submit button, submits nothing the browser
 * checks.
 */
export function failsValidation(scope: HTMLFormElement | Document, submitter?: Element): boolean {
  if (!isForm(scope) || scope.noValidate) return false;
  const button = submitter?.closest("button, input, [role=button]");
  if (button) {
    const type = (button as HTMLInputElement).type;
    const submits =
      (button.localName === "button" || button.localName === "input") &&
      (type === "submit" || type === "image");
    if (!submits || (button as HTMLButtonElement).formNoValidate) return false;
  }
  return Array.from(scope.elements).some(
    (element) =>
      (element as HTMLInputElement).willValidate && !(element as HTMLInputElement).validity.valid,
  );
}

/**
 * Whether clicking `target` submits a login: a form's submit button, or a button a page
 * handles in script that says it submits. Not, say, the button showing the password.
 */
export function submitsLogin(target: Element): boolean {
  const button = target.closest("button, input, [role=button]");
  if (button instanceof HTMLButtonElement || button instanceof HTMLInputElement) {
    if (button.type === "submit" || button.type === "image") return true;
    if (button.type !== "button") return false;
  }
  if (!button) return false;
  const label = [
    button.textContent,
    button instanceof HTMLInputElement ? button.value : "",
    button.getAttribute("aria-label"),
    button.getAttribute("title"),
  ].join(" ");
  return SUBMIT_LABEL.test(label) && !NOT_SUBMIT_LABEL.test(label);
}

/** What the user submitted in a page, as the extension is told it. */
export type Submission =
  | { type: "submitted"; login: SubmittedLogin; submitUrl?: string }
  | { type: "username-step"; username: string };

/**
 * Watches `view`'s page for what the user submits, by a form, a button that says it submits,
 * or Enter in a sign-in field, and tells `send` the login, or a first step's username alone.
 * Nothing is told until the user submits; `byUser` says whether they did, rather than the
 * page's own scripts, which could get a password of their choosing offered as an Entry's.
 * Telling the same login twice is fine: the extension offers it once.
 */
export function watchSubmissions(
  view: Window,
  send: (submission: Submission) => void,
  byUser: (event: Event) => boolean,
): () => void {
  const document = view.document;
  const seen: SeenPasswords = new WeakSet();
  /** The element the event happened on, inside open shadow roots too. */
  const origin = (event: Event) => event.composedPath()[0] ?? event.target;
  const scopeOf = (element: Element) => element.closest("form") ?? document;
  const tell = (scope: HTMLFormElement | Document, submitter?: Element) => {
    if (failsValidation(scope, submitter)) return;
    const login = submittedLogin(scope, seen);
    if (login) {
      send({ type: "submitted", login, submitUrl: isForm(scope) ? scope.action : undefined });
      return;
    }
    const username = submittedUsername(scope, seen);
    if (username) send({ type: "username-step", username });
  };
  const onSubmit = (event: Event) => {
    const form = event.target as Node | null;
    if (byUser(event) && form?.nodeType === Node.ELEMENT_NODE && (form as Element).localName === "form") {
      tell(form as HTMLFormElement);
    }
  };
  const onClick = (event: Event) => {
    const target = origin(event) as Node;
    if (!byUser(event) || target?.nodeType !== Node.ELEMENT_NODE) return;
    if (submitsLogin(target as Element)) tell(scopeOf(target as Element), target as Element);
  };
  const onKeyDown = (event: Event) => {
    const input = origin(event);
    if (
      byUser(event) &&
      (event as KeyboardEvent).key === "Enter" &&
      isInput(input) &&
      (isPasswordField(input, seen) || TEXT_TYPES.has(input.type))
    ) {
      tell(scopeOf(input));
    }
  };
  // A password field the user types in is remembered, should they show the password after.
  const onInput = (event: Event) => {
    const input = origin(event);
    if (isInput(input) && input.type === "password") seen.add(input);
  };
  view.addEventListener("submit", onSubmit, true);
  view.addEventListener("click", onClick, true);
  view.addEventListener("keydown", onKeyDown, true);
  view.addEventListener("input", onInput, true);
  view.addEventListener("focusin", onInput, true);
  return () => {
    view.removeEventListener("submit", onSubmit, true);
    view.removeEventListener("click", onClick, true);
    view.removeEventListener("keydown", onKeyDown, true);
    view.removeEventListener("input", onInput, true);
    view.removeEventListener("focusin", onInput, true);
  };
}

declare global {
  // In the extension's isolated world, shared by the page script and the Field icons script,
  // which are bundled apart: a page keeps one watcher.
  var keefastCapture: boolean | undefined;
}

/**
 * {@link watchSubmissions}, once per page however many of the extension's scripts ask. Returns
 * what stops it, when this call started it.
 */
export function watchSubmissionsOnce(
  view: Window,
  send: (submission: Submission) => void,
  byUser: (event: Event) => boolean,
): () => void {
  if (globalThis.keefastCapture) return () => {};
  globalThis.keefastCapture = true;
  const stop = watchSubmissions(view, send, byUser);
  return () => {
    stop();
    globalThis.keefastCapture = undefined;
  };
}
