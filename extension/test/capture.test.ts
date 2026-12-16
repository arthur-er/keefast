// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from "vitest";
import {
  type Submission,
  failsValidation,
  submitsLogin,
  submittedLogin,
  submittedUsername,
  watchSubmissions,
} from "../src/capture";

/** Lays out the page and types `values` into its fields, by id. */
function page(html: string, values: Record<string, string> = {}): Document {
  document.body.innerHTML = html;
  for (const [id, value] of Object.entries(values)) {
    (document.getElementById(id) as HTMLInputElement).value = value;
  }
  return document;
}

function form(id = "form"): HTMLFormElement {
  return document.getElementById(id) as HTMLFormElement;
}

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("a sign-in", () => {
  it("is the username and password the user typed", () => {
    page(
      `<form id="form">
        <input id="user" type="text"><input id="pass" type="password">
      </form>`,
      { user: "alice", pass: "s3cret" },
    );

    expect(submittedLogin(form())).toEqual({ username: "alice", password: "s3cret" });
  });

  it("takes the username field marked as such over other text fields", () => {
    page(
      `<form id="form">
        <input id="user" type="email" autocomplete="username">
        <input id="code" type="text"><input id="pass" type="password">
      </form>`,
      { user: "alice@example.com", code: "1234", pass: "s3cret" },
    );

    expect(submittedLogin(form())?.username).toBe("alice@example.com");
  });

  it("recognises username webauthn and section-prefixed autocomplete tokens", () => {
    page(
      `<form id="form">
        <input id="user" type="text" autocomplete="section-login username webauthn">
        <input id="code" type="text"><input id="pass" type="password" autocomplete="section-login current-password">
      </form>`,
      { user: "alice", code: "1234", pass: "s3cret" },
    );

    expect(submittedLogin(form())).toEqual({ username: "alice", password: "s3cret" });
  });

  it("takes the text field just before the password", () => {
    page(
      `<form id="form">
        <input id="company" type="text"><input id="user" type="text">
        <input id="pass" type="password">
      </form>`,
      { company: "acme", user: "alice", pass: "s3cret" },
    );

    expect(submittedLogin(form())?.username).toBe("alice");
  });

  it("may have no username", () => {
    page(`<form id="form"><input id="pass" type="password"></form>`, { pass: "s3cret" });

    expect(submittedLogin(form())).toEqual({ username: "", password: "s3cret" });
  });

  it("ignores text fields after the password, such as a one-time code", () => {
    page(
      `<form id="form"><input id="pass" type="password"><input id="otp" type="text"></form>`,
      { pass: "s3cret", otp: "123456" },
    );

    expect(submittedLogin(form())?.username).toBe("");
  });

  it("is only what is in the submitted form", () => {
    page(
      `<form id="search"><input id="q" type="text"></form>
      <form id="form"><input id="user" type="text"><input id="pass" type="password"></form>`,
      { q: "shoes", user: "alice", pass: "s3cret" },
    );

    expect(submittedLogin(form())?.username).toBe("alice");
    expect(submittedLogin(form("search"))).toBeUndefined();
  });

  it("is found among fields outside any form", () => {
    page(
      `<form id="form"><input id="q" type="text"><input id="other" type="password"></form>
      <input id="user" type="text"><input id="pass" type="password">`,
      { q: "shoes", other: "x", user: "alice", pass: "s3cret" },
    );

    expect(submittedLogin(document)).toEqual({ username: "alice", password: "s3cret" });
  });

  it("is nothing without a password typed", () => {
    page(
      `<form id="form"><input id="user" type="text"><input id="pass" type="password"></form>`,
      { user: "alice" },
    );

    expect(submittedLogin(form())).toBeUndefined();
  });

  it("doesn't capture a password-typed one-time-code field as a password", () => {
    page(
      `<form id="form"><input id="otp" type="password" autocomplete="one-time-code"></form>`,
      { otp: "123456" },
    );

    expect(submittedLogin(form())).toBeUndefined();
  });
});

describe("a sign-up", () => {
  it("is the new password, typed twice", () => {
    page(
      `<form id="form">
        <input id="user" type="email"><input id="new" type="password">
        <input id="again" type="password">
      </form>`,
      { user: "alice@example.com", new: "fresh-one", again: "fresh-one" },
    );

    expect(submittedLogin(form())).toEqual({
      username: "alice@example.com",
      password: "fresh-one",
    });
  });

  it("is the field marked as a new password", () => {
    page(
      `<form id="form">
        <input id="user" type="text"><input id="new" type="password" autocomplete="new-password">
      </form>`,
      { user: "alice", new: "fresh-one" },
    );

    expect(submittedLogin(form())).toEqual({ username: "alice", password: "fresh-one" });
  });

  it("is nothing when the new password was mistyped the second time", () => {
    page(
      `<form id="form">
        <input id="new" type="password" autocomplete="new-password">
        <input id="again" type="password" autocomplete="new-password">
      </form>`,
      { new: "fresh-one", again: "fresh-onw" },
    );

    expect(submittedLogin(form())).toBeUndefined();
  });
});

describe("a password change", () => {
  it("is the new password, with the current one it replaces", () => {
    page(
      `<form id="form">
        <input id="current" type="password"><input id="new" type="password">
        <input id="again" type="password">
      </form>`,
      { current: "old-one", new: "fresh-one", again: "fresh-one" },
    );

    expect(submittedLogin(form())).toEqual({
      username: "",
      password: "fresh-one",
      current: "old-one",
    });
  });

  it("may have no confirmation, when its fields are marked", () => {
    page(
      `<form id="form">
        <input id="current" type="password" autocomplete="current-password">
        <input id="new" type="password">
      </form>`,
      { current: "old-one", new: "fresh-one" },
    );

    expect(submittedLogin(form())).toMatchObject({ password: "fresh-one", current: "old-one" });
  });

  it("is nothing when two unmarked passwords differ: a mistyped sign-up, or a change?", () => {
    page(
      `<form id="form"><input id="one" type="password"><input id="two" type="password"></form>`,
      { one: "fresh-one", two: "fresh-onw" },
    );

    expect(submittedLogin(form())).toBeUndefined();
  });

  it("follows the fields' autocomplete marks over their order", () => {
    page(
      `<form id="form">
        <input id="new" type="password" autocomplete="new-password">
        <input id="current" type="password" autocomplete="current-password">
      </form>`,
      { new: "fresh-one", current: "old-one" },
    );

    expect(submittedLogin(form())).toMatchObject({ password: "fresh-one", current: "old-one" });
  });

  it("recognises section-prefixed password change autocomplete tokens", () => {
    page(
      `<form id="form">
        <input id="new" type="password" autocomplete="section-change new-password">
        <input id="current" type="password" autocomplete="section-change current-password">
      </form>`,
      { new: "fresh-one", current: "old-one" },
    );

    expect(submittedLogin(form())).toMatchObject({ password: "fresh-one", current: "old-one" });
  });

  it("takes the username from a hidden username field, as change forms have", () => {
    page(
      `<form id="form">
        <input id="user" type="text" autocomplete="username" style="display: none">
        <input id="current" type="password"><input id="new" type="password">
        <input id="again" type="password">
      </form>`,
      { user: "alice", current: "old-one", new: "fresh-one", again: "fresh-one" },
    );

    expect(submittedLogin(form())?.username).toBe("alice");
  });

  it("is nothing when the new password was mistyped the second time", () => {
    page(
      `<form id="form">
        <input id="current" type="password"><input id="new" type="password">
        <input id="again" type="password">
      </form>`,
      { current: "old-one", new: "fresh-one", again: "fresh-onw" },
    );

    expect(submittedLogin(form())).toBeUndefined();
  });

  it("is a plain sign-in when the new password is the current one", () => {
    page(
      `<form id="form">
        <input id="current" type="password" autocomplete="current-password">
        <input id="new" type="password" autocomplete="new-password">
      </form>`,
      { current: "same-one", new: "same-one" },
    );

    expect(submittedLogin(form())).toEqual({ username: "", password: "same-one" });
  });

  it("ignores password fields left empty", () => {
    page(
      `<form id="form">
        <input id="user" type="text"><input id="pass" type="password">
        <input id="unused" type="password">
      </form>`,
      { user: "alice", pass: "s3cret" },
    );

    expect(submittedLogin(form())).toEqual({ username: "alice", password: "s3cret" });
  });
});

describe("a click that submits a login", () => {
  const clicked = (html: string) => {
    document.body.innerHTML = `<form>${html}</form>`;
    return submitsLogin(document.getElementById("clicked")!);
  };

  it("is true of a form's submit buttons", () => {
    expect(clicked(`<button id="clicked">Go</button>`)).toBe(true);
    expect(clicked(`<input id="clicked" type="submit" value="Go">`)).toBe(true);
  });

  it("is true of a scripted button that says it signs in", () => {
    expect(clicked(`<button id="clicked" type="button">Sign in</button>`)).toBe(true);
    expect(clicked(`<div id="clicked" role="button">Log in</div>`)).toBe(true);
    expect(clicked(`<button id="clicked" type="button" aria-label="Continue">→</button>`)).toBe(
      true,
    );
  });

  it("is false of buttons that don't submit, like showing the password", () => {
    expect(clicked(`<button id="clicked" type="button">Show password</button>`)).toBe(false);
    expect(clicked(`<button id="clicked" type="button">Forgot password?</button>`)).toBe(false);
    expect(clicked(`<button id="clicked" type="button" aria-label="Show">👁</button>`)).toBe(
      false,
    );
  });

  it("is true of what is inside a submit button", () => {
    document.body.innerHTML = `<form><button><span id="clicked">Sign in</span></button></form>`;

    expect(submitsLogin(document.getElementById("clicked")!)).toBe(true);
  });

  it("is false of what isn't a button", () => {
    expect(clicked(`<input id="clicked" type="text">`)).toBe(false);
    expect(clicked(`<p id="clicked">Sign in</p>`)).toBe(false);
  });

  it("is true of scripted buttons that sign in, in other languages", () => {
    for (const label of [
      "Anmelden",
      "Weiter",
      "Se connecter",
      "Suivant",
      "Iniciar sesión",
      "Siguiente",
      "Entrar",
      "Próximo",
      "Accedi",
      "Inloggen",
      "Zaloguj się",
      "Войти",
      "ログイン",
      "次へ",
      "登录",
      "下一步",
      "로그인",
    ]) {
      expect(clicked(`<button id="clicked" type="button">${label}</button>`), label).toBe(true);
    }
  });

  it("is false of buttons showing the password or going back, in other languages", () => {
    for (const label of [
      "Passwort anzeigen",
      "Afficher le mot de passe",
      "Mostrar contraseña",
      "Zurück",
      "Retour",
      "Показать пароль",
      "パスワードを表示",
      "显示密码",
    ]) {
      expect(clicked(`<button id="clicked" type="button">${label}</button>`), label).toBe(false);
    }
  });
});

describe("a password the user showed before submitting", () => {
  it("counts, as a text field marked as a password", () => {
    page(
      `<form id="form">
        <input id="user" type="email"><input id="pass" type="text" autocomplete="current-password">
      </form>`,
      { user: "alice@example.com", pass: "s3cret" },
    );

    expect(submittedLogin(form())).toEqual({ username: "alice@example.com", password: "s3cret" });
  });

  it("counts, as a text field named as a password", () => {
    page(
      `<form id="form"><input id="user" type="text" name="login"><input id="pass" type="text" name="user_password"></form>`,
      { user: "alice", pass: "s3cret" },
    );

    expect(submittedLogin(form())).toEqual({ username: "alice", password: "s3cret" });
  });

  it("counts, when it was a password field as the user typed it", () => {
    page(
      `<form id="form"><input id="user" type="text"><input id="pass" type="password"></form>`,
      { user: "alice", pass: "s3cret" },
    );
    const seen = new WeakSet([document.getElementById("pass") as HTMLInputElement]);
    // The page's show-password button.
    document.getElementById("pass")!.setAttribute("type", "text");

    expect(submittedLogin(form())).toBeUndefined();
    expect(submittedLogin(form(), seen)).toEqual({ username: "alice", password: "s3cret" });
  });
});

describe("a sign-in's first step", () => {
  it("submits the username alone", () => {
    page(`<form id="form"><input id="email" type="email" name="identifier"></form>`, {
      email: "alice@example.com",
    });

    expect(submittedLogin(form())).toBeUndefined();
    expect(submittedUsername(form())).toBe("alice@example.com");
  });

  it("submits the field marked as the username over others", () => {
    page(
      `<form id="form"><input id="org" type="text" name="org"><input id="user" type="text" autocomplete="username"></form>`,
      { org: "acme", user: "alice" },
    );

    expect(submittedUsername(form())).toBe("alice");
  });

  it("is no username when a password was typed with it, or nothing like a username was", () => {
    page(
      `<form id="form"><input id="user" type="email"><input id="pass" type="password"></form>`,
      { user: "alice@example.com", pass: "s3cret" },
    );
    expect(submittedUsername(form())).toBeUndefined();

    page(`<form id="form"><input id="q" type="text" name="q"></form>`, { q: "shoes" });
    expect(submittedUsername(form())).toBeUndefined();
  });
});

describe("a form the browser won't submit", () => {
  it("fails its validation with a required field empty or an invalid email", () => {
    page(
      `<form id="form"><input id="user" type="email" required><input id="pass" type="password" required>
      <button id="go">Sign in</button></form>`,
      { user: "not-an-email", pass: "s3cret" },
    );

    expect(failsValidation(form(), document.getElementById("go")!)).toBe(true);
  });

  it("passes when the form doesn't validate, or a button the page scripts submits it", () => {
    page(
      `<form id="form" novalidate><input id="user" type="email" required></form>`,
      { user: "not-an-email" },
    );
    expect(failsValidation(form())).toBe(false);

    page(
      `<form id="form"><input id="user" type="email" required><button id="go" type="button">Sign in</button></form>`,
      { user: "not-an-email" },
    );
    expect(failsValidation(form(), document.getElementById("go")!)).toBe(false);
  });
});

describe("watching what the user submits", () => {
  let told: Submission[];
  let stop: () => void;
  const watch = (byUser = true) => {
    told = [];
    stop = watchSubmissions(window, (submission) => told.push(submission), () => byUser);
  };
  const type = (id: string, value: string) => {
    const input = document.getElementById(id) as HTMLInputElement;
    input.value = value;
    input.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  };
  const click = (target: Element) =>
    target.dispatchEvent(new MouseEvent("click", { bubbles: true, composed: true }));

  it("tells the login the user submits by a form's submit button", () => {
    page(`<form id="form" action="/session"><input id="user" type="text"><input id="pass" type="password"><button id="go">Sign in</button></form>`);
    watch();
    type("user", "alice");
    type("pass", "s3cret");

    form().addEventListener("submit", (event) => event.preventDefault());
    click(document.getElementById("go")!);
    stop();

    expect(told[0]).toEqual({
      type: "submitted",
      login: { username: "alice", password: "s3cret" },
      submitUrl: `${location.origin}/session`,
    });
  });

  it("tells a first step's username alone, by Enter", () => {
    page(`<form id="form"><input id="email" type="email" name="identifier"></form>`);
    watch();
    type("email", "alice@example.com");

    document
      .getElementById("email")!
      .dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, composed: true }));
    stop();

    expect(told).toEqual([{ type: "username-step", username: "alice@example.com" }]);
  });

  it("tells a password the user typed then showed before submitting", () => {
    page(`<form id="form"><input id="user" type="text"><input id="pass" type="password" name="secret"><button id="go" type="button">Sign in</button></form>`);
    watch();
    type("user", "alice");
    type("pass", "s3cret");
    document.getElementById("pass")!.setAttribute("type", "text");

    click(document.getElementById("go")!);
    stop();

    expect(told).toEqual([
      { type: "submitted", login: { username: "alice", password: "s3cret" }, submitUrl: expect.any(String) },
    ]);
  });

  it("tells a login submitted from a web component's shadow root", () => {
    page(`<sign-in-form></sign-in-form>`);
    const root = document.querySelector("sign-in-form")!.attachShadow({ mode: "open" });
    root.innerHTML = `<input id="user" type="text"><input id="pass" type="password"><button id="go" type="button">Log in</button>`;
    watch();
    (root.getElementById("user") as HTMLInputElement).value = "alice";
    (root.getElementById("pass") as HTMLInputElement).value = "s3cret";

    click(root.getElementById("go")!);
    stop();

    expect(told).toEqual([
      { type: "submitted", login: { username: "alice", password: "s3cret" }, submitUrl: undefined },
    ]);
  });

  it("tells nothing when the browser refuses the form, or the page's scripts submit it", () => {
    page(`<form id="form"><input id="user" type="email" required><input id="pass" type="password"><button id="go">Sign in</button></form>`);
    watch();
    type("user", "alice");
    type("pass", "s3cret");
    click(document.getElementById("go")!);
    stop();
    expect(told).toEqual([]);

    page(`<form id="form"><input id="user" type="text"><input id="pass" type="password"><button id="go">Sign in</button></form>`);
    watch(false);
    type("user", "alice");
    type("pass", "s3cret");
    form().addEventListener("submit", (event) => event.preventDefault());
    click(document.getElementById("go")!);
    stop();
    expect(told).toEqual([]);
  });
});
