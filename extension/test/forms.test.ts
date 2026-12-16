// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  fillLogin,
  fillNewPassword,
  fillTotp,
  findLoginFields,
  findNewPasswordFields,
  findTotpFields,
  isPaymentShortcut,
  MAX_SHADOW_ROOTS,
  pageFields,
} from "../src/forms";

function page(html: string): Document {
  document.body.innerHTML = html;
  return document;
}

function byId(id: string): HTMLInputElement {
  return document.getElementById(id) as HTMLInputElement;
}

const alice = { username: "alice", password: "s3cret" };

beforeEach(() => {
  document.head.innerHTML = "";
  document.body.innerHTML = "";
});

describe("findLoginFields", () => {
  it("finds the username and password of a plain sign-in form", () => {
    page(`
      <form action="/session">
        <input id="user" name="username" type="text">
        <input id="pass" name="password" type="password">
      </form>`);

    const fields = findLoginFields(document);

    expect(fields?.username).toBe(byId("user"));
    expect(fields?.password).toBe(byId("pass"));
  });

  it("takes the text field just before the password, not a search box before it", () => {
    page(`
      <form><input id="search" type="search"><input id="other" type="text"></form>
      <form>
        <input id="email" type="email">
        <input id="pass" type="password">
      </form>`);

    const fields = findLoginFields(document);

    expect(fields?.username).toBe(byId("email"));
    expect(fields?.password).toBe(byId("pass"));
  });

  it("prefers the field marked autocomplete=username", () => {
    page(`
      <form>
        <input id="user" type="text" autocomplete="username">
        <input id="code" type="text">
        <input id="pass" type="password">
      </form>`);

    expect(findLoginFields(document)?.username).toBe(byId("user"));
  });

  it("recognises autocomplete tokens with webauthn and section prefixes", () => {
    page(`
      <form>
        <input id="user" type="text" name="f1" autocomplete="username webauthn">
        <input id="other" type="text">
        <input id="new" type="password" autocomplete="section-signup new-password">
        <input id="current" type="password" autocomplete="section-login current-password">
      </form>`);

    const fields = findLoginFields(document);

    expect(fields?.username).toBe(byId("user"));
    expect(fields?.password).toBe(byId("current"));

    page(`<form><input id="passkey" type="text" name="f1" autocomplete="section-signin username webauthn"></form>`);

    expect(findLoginFields(document)?.username).toBe(byId("passkey"));
  });

  it("finds fields outside any form", () => {
    page(`<div><input id="user" type="text"><input id="pass" type="password"></div>`);

    const fields = findLoginFields(document);

    expect(fields?.username).toBe(byId("user"));
    expect(fields?.password).toBe(byId("pass"));
  });

  it("prefers the current password over a new one", () => {
    page(`
      <form>
        <input id="user" type="text">
        <input id="new" type="password" autocomplete="new-password">
        <input id="current" type="password" autocomplete="current-password">
      </form>`);

    expect(findLoginFields(document)?.password).toBe(byId("current"));
  });

  it("skips hidden, disabled and read-only fields", () => {
    page(`
      <style>.gone { display: none } .ghost { visibility: hidden }</style>
      <form>
        <input id="trap-user" type="text" class="gone">
        <input id="trap-pass" type="password" class="gone">
      </form>
      <div style="opacity: 0"><input id="faded" type="password"></div>
      <form>
        <input id="user" type="text">
        <input id="locked" type="text" readonly>
        <input id="ghost" type="password" class="ghost">
        <input id="off" type="password" disabled>
        <input id="hidden-attr" type="password" hidden>
        <input id="pass" type="password">
      </form>`);

    const fields = findLoginFields(document);

    expect(fields?.username).toBe(byId("user"));
    expect(fields?.password).toBe(byId("pass"));
  });

  describe("with the page laid out", () => {
    // jsdom doesn't lay pages out: give each field the box a browser would.
    const boxes = new Map<string, DOMRect>();
    beforeEach(() => {
      vi.spyOn(HTMLElement.prototype, "getClientRects").mockImplementation(function (
        this: HTMLElement,
      ) {
        const box = boxes.get(this.id) ?? new DOMRect(100, 100, 200, 30);
        return [box] as unknown as DOMRectList;
      });
    });
    afterEach(() => {
      vi.restoreAllMocks();
      boxes.clear();
    });

    it("skips fields moved off the page or shrunk to nothing", () => {
      page(`
        <form>
          <input id="off-user" type="text"><input id="off-pass" type="password">
        </form>
        <form>
          <input id="tiny-user" type="text"><input id="tiny-pass" type="password">
        </form>
        <form><input id="user" type="text"><input id="pass" type="password"></form>`);
      boxes.set("off-user", new DOMRect(-5000, 100, 200, 30));
      boxes.set("off-pass", new DOMRect(100, -5000, 200, 30));
      boxes.set("tiny-user", new DOMRect(100, 100, 0, 0));
      boxes.set("tiny-pass", new DOMRect(100, 100, 1, 1));

      const fields = findLoginFields(document);

      expect(fields?.username).toBe(byId("user"));
      expect(fields?.password).toBe(byId("pass"));
    });
  });

  it("finds a username-only step of a sign-in", () => {
    page(`
      <form>
        <input id="search" type="search">
        <input id="email" type="email" name="identifier">
      </form>`);

    const fields = findLoginFields(document);

    expect(fields?.username).toBe(byId("email"));
    expect(fields?.password).toBeUndefined();
  });

  it("finds a password-only step of a sign-in", () => {
    page(`<form><input id="pass" type="password"></form>`);

    const fields = findLoginFields(document);

    expect(fields?.username).toBeUndefined();
    expect(fields?.password).toBe(byId("pass"));
  });

  it("finds nothing on a page without a login form", () => {
    page(`
      <form><input type="search" name="q"><input type="text" name="comment"></form>
      <input type="checkbox">`);

    expect(findLoginFields(document)).toBeUndefined();
  });

  it("gives the form's action as where the login is submitted", () => {
    page(`
      <form action="https://login.example.org/session">
        <input type="text"><input type="password">
      </form>`);

    expect(findLoginFields(document)?.submitUrl).toBe("https://login.example.org/session");
  });

  it("doesn't take a 2FA field for a username", () => {
    page(`<form><input type="text" name="account-otp" autocomplete="one-time-code"></form>`);

    expect(findLoginFields(document)).toBeUndefined();
  });

  it("has no submit URL for fields outside a form", () => {
    page(`<input type="text"><input type="password">`);

    expect(findLoginFields(document)?.submitUrl).toBeUndefined();
  });
});

describe("fillLogin", () => {
  it("fills the fields and tells the page they changed", () => {
    page(`<form><input id="user" type="text"><input id="pass" type="password"></form>`);
    const events: string[] = [];
    for (const id of ["user", "pass"]) {
      for (const type of ["input", "change"]) {
        byId(id).addEventListener(type, () => events.push(`${id}:${type}`));
      }
    }

    const filled = fillLogin(document, location.origin, alice);

    expect(filled).toBe(true);
    expect(byId("user").value).toBe("alice");
    expect(byId("pass").value).toBe("s3cret");
    expect(events).toEqual(["user:input", "user:change", "pass:input", "pass:change"]);
  });

  it("fills only the username on a username-only step", () => {
    page(`<form><input id="email" type="email"></form>`);

    expect(fillLogin(document, location.origin, alice)).toBe(true);
    expect(byId("email").value).toBe("alice");
  });

  it("refuses to fill a page from another origin than the login was asked for", () => {
    page(`<form><input id="user" type="text"><input id="pass" type="password"></form>`);

    const filled = fillLogin(document, "https://bank.example", alice);

    expect(filled).toBe(false);
    expect(byId("user").value).toBe("");
    expect(byId("pass").value).toBe("");
  });

  it("fills nothing on a page without a login form", () => {
    page(`<form><input type="search"></form>`);

    expect(fillLogin(document, location.origin, alice)).toBe(false);
  });

  it("keeps pre-filled fields intact when the Entry's username or password is empty", () => {
    page(`<form><input id="user" type="text" value="prefilled@example.com"><input id="pass" type="password"></form>`);
    const userEvents: string[] = [];
    byId("user").addEventListener("input", () => userEvents.push("input"));
    byId("user").addEventListener("change", () => userEvents.push("change"));

    expect(fillLogin(document, location.origin, { username: "", password: "s3cret" })).toBe(true);
    expect(byId("user").value).toBe("prefilled@example.com");
    expect(byId("pass").value).toBe("s3cret");
    expect(userEvents).toEqual([]);

    page(`<form><input id="user" type="text"><input id="pass" type="password" value="existing"></form>`);
    expect(fillLogin(document, location.origin, { username: "alice", password: "" })).toBe(true);
    expect(byId("user").value).toBe("alice");
    expect(byId("pass").value).toBe("existing");

    page(`<form><input id="email" type="email" value="prefilled@example.com"></form>`);
    expect(fillLogin(document, location.origin, { username: "", password: "s3cret" })).toBe(false);
    expect(byId("email").value).toBe("prefilled@example.com");
  });
});

/** A 6-digit code's fields, one for each digit. */
const digits = [0, 1, 2, 3, 4, 5]
  .map((i) => `<input id="d${i}" type="text" maxlength="1">`)
  .join("");

describe("findTotpFields", () => {
  it("finds the field marked autocomplete=one-time-code", () => {
    page(`<form><input id="code" type="text" autocomplete="one-time-code"></form>`);

    expect(findTotpFields(document)).toEqual([byId("code")]);
  });

  it("finds a 2FA field with a section-prefixed one-time-code autocomplete token", () => {
    page(`<form><input id="code" type="text" autocomplete="section-2fa one-time-code"></form>`);

    expect(findTotpFields(document)).toEqual([byId("code")]);
  });

  it("finds a password-typed field marked autocomplete=one-time-code without treating it as a login password", () => {
    page(`<form><input id="code" type="password" autocomplete="one-time-code"></form>`);

    expect(findTotpFields(document)).toEqual([byId("code")]);
    expect(findLoginFields(document)).toBeUndefined();
    expect(findNewPasswordFields(document)).toEqual([]);
    expect(pageFields(document)).toMatchObject({ login: false, totp: true, newPassword: false });
  });

  it.each([
    `<input id="code" type="text" name="totp">`,
    `<input id="code" type="tel" name="otp_code">`,
    `<input id="code" type="number" name="twoFactorCode">`,
    `<input id="code" type="text" placeholder="Authenticator code">`,
    `<input id="code" type="text" aria-label="6-digit verification code">`,
    `<input id="code" type="text" name="mfa">`,
    `<input id="code" type="text" name="code" maxlength="6">`,
    `<input id="code" type="text" name="token" inputmode="numeric">`,
  ])("finds a field named like a 2FA code: %s", (field) => {
    page(`<form>${field}</form>`);

    expect(findTotpFields(document)).toEqual([byId("code")]);
  });

  it.each([
    `<input type="text" name="promo_code" maxlength="6">`,
    `<input type="text" name="postal-code" maxlength="6">`,
    `<input type="text" name="code">`,
    `<input type="text" name="username">`,
    `<input type="password" name="otp">`,
    `<input type="text" name="otp" disabled>`,
    `<input type="text" name="otp" style="display: none">`,
  ])("doesn't take other fields for a 2FA code: %s", (field) => {
    page(`<form>${field}</form>`);

    expect(findTotpFields(document)).toEqual([]);
  });

  it("finds a code split into a field for each digit", () => {
    page(`
      <form>
        <p>Enter the code from your authenticator app.</p>
        <input id="search" type="text" maxlength="1">
        <div>${digits}</div>
      </form>`);

    expect(findTotpFields(document)).toEqual([0, 1, 2, 3, 4, 5].map((i) => byId(`d${i}`)));
  });

  it("finds digit fields each in a box of its own", () => {
    const boxed = Array(6).fill(`<span><input maxlength="1"></span>`);
    page(`<form>Verification code ${boxed.join("")}</form>`);

    expect(findTotpFields(document)).toHaveLength(6);
  });

  it("doesn't take digit fields that don't ask for a code for one", () => {
    page(`<form>Your card's PIN ${digits}</form>`);
    expect(findTotpFields(document)).toEqual([]);

    page(`<form>Enter the promo code ${digits}</form>`);
    expect(findTotpFields(document)).toEqual([]);

    page(`
      <form>
        <h1>Gift code</h1>
        <p>Enter the 6 characters below</p>
        <div>${digits}</div>
      </form>`);
    expect(findTotpFields(document)).toEqual([]);

    page(`
      <form>
        <p>Enter the code</p>
        <div role="group" aria-label="Invite code">${digits}</div>
      </form>`);
    expect(findTotpFields(document)).toEqual([]);
  });

  it("finds split-digit 2FA fields even when unrelated country, gift, captcha, area or invite text appears elsewhere", () => {
    page(`
      <header><nav>Gift cards · Invite friends · Member area</nav></header>
      <main>
        <section>
          <p>Enter your 6-digit verification code</p>
          <div class="digits">${digits}</div>
        </section>
      </main>
      <footer>Country: United States · Protected by reCAPTCHA</footer>`);

    expect(findTotpFields(document)).toEqual([0, 1, 2, 3, 4, 5].map((i) => byId(`d${i}`)));

    page(`
      <form>
        <label for="country">Country</label>
        <select id="country"><option>US</option></select>
        <p>Enter the 6-digit verification code</p>
        <div class="digits">${digits}</div>
        <button type="submit">Verify</button>
        <p>Protected by reCAPTCHA</p>
      </form>`);

    expect(findTotpFields(document)).toEqual([0, 1, 2, 3, 4, 5].map((i) => byId(`d${i}`)));
  });

  it("prefers the marked field over digit fields", () => {
    page(`
      <form>
        ${digits}
        <input id="code" type="text" autocomplete="one-time-code">
      </form>`);

    expect(findTotpFields(document)).toEqual([byId("code")]);
  });
});

describe("fillTotp", () => {
  it("fills the code and tells the page it changed", () => {
    page(`<form><input id="code" type="text" autocomplete="one-time-code"></form>`);
    const events: string[] = [];
    byId("code").addEventListener("input", () => events.push("input"));

    expect(fillTotp(document, location.origin, "123456")).toBe(true);
    expect(byId("code").value).toBe("123456");
    expect(events).toEqual(["input"]);
  });

  it("fills a digit into each of the code's digit fields", () => {
    page(`<form>Enter your 2FA code ${digits}</form>`);

    expect(fillTotp(document, location.origin, "123456")).toBe(true);
    expect([0, 1, 2, 3, 4, 5].map((i) => byId(`d${i}`).value).join("")).toBe("123456");
  });

  it("refuses to fill a page from another origin than the code was asked for", () => {
    page(`<form><input id="code" type="text" autocomplete="one-time-code"></form>`);

    expect(fillTotp(document, "https://bank.example", "123456")).toBe(false);
    expect(byId("code").value).toBe("");
  });

  it("fills nothing on a page without a 2FA field", () => {
    page(`<form><input type="text" name="username"></form>`);

    expect(fillTotp(document, location.origin, "123456")).toBe(false);
  });
});

describe("findNewPasswordFields", () => {
  it("finds the fields marked autocomplete=new-password", () => {
    page(`
      <form>
        <input id="current" type="password" autocomplete="current-password">
        <input id="new" type="password" autocomplete="new-password">
        <input id="again" type="password" autocomplete="new-password">
      </form>`);

    expect(findNewPasswordFields(document)).toEqual([byId("new"), byId("again")]);
  });

  it("finds new password fields with section-prefixed autocomplete tokens", () => {
    page(`
      <form>
        <input id="current" type="password" autocomplete="section-change current-password">
        <input id="new" type="password" autocomplete="section-change new-password">
        <input id="again" type="password" autocomplete="section-change new-password">
      </form>`);

    expect(findNewPasswordFields(document)).toEqual([byId("new"), byId("again")]);

    page(`<form><input id="lone" type="password" autocomplete="section-signup new-password"></form>`);

    expect(findNewPasswordFields(document)).toEqual([byId("lone")]);
  });

  it("finds a sign-up's password and its confirmation, unmarked", () => {
    page(`
      <form>
        <input type="email">
        <input id="pass" type="password"><input id="again" type="password">
      </form>`);

    expect(findNewPasswordFields(document)).toEqual([byId("pass"), byId("again")]);
  });

  it("finds the new password and its confirmation of a password change, unmarked", () => {
    page(`
      <form>
        <input id="current" type="password">
        <input id="new" type="password"><input id="again" type="password">
      </form>`);

    expect(findNewPasswordFields(document)).toEqual([byId("new"), byId("again")]);
  });

  it("finds a lone password field named as a new one", () => {
    page(`<form><input type="email"><input id="pass" type="password" name="new_password"></form>`);

    expect(findNewPasswordFields(document)).toEqual([byId("pass")]);
  });

  it("doesn't take a sign-in's password for a new one", () => {
    page(`<form><input type="text"><input type="password" name="password"></form>`);

    expect(findNewPasswordFields(document)).toEqual([]);
  });
});

describe("fillNewPassword", () => {
  it("fills the new password and its confirmation", () => {
    page(`
      <form>
        <input id="current" type="password" autocomplete="current-password">
        <input id="new" type="password" autocomplete="new-password">
        <input id="again" type="password" autocomplete="new-password">
      </form>`);

    expect(fillNewPassword(document, location.origin, "G3n!")).toBe(true);
    expect([byId("current"), byId("new"), byId("again")].map((f) => f.value)).toEqual([
      "",
      "G3n!",
      "G3n!",
    ]);
  });

  it("refuses to fill a page from another origin than the password was made for", () => {
    page(`<form><input id="new" type="password" autocomplete="new-password"></form>`);

    expect(fillNewPassword(document, "https://bank.example", "G3n!")).toBe(false);
    expect(byId("new").value).toBe("");
  });

  it("fills nothing on a page without new password fields", () => {
    page(`<form><input type="text"><input type="password"></form>`);

    expect(fillNewPassword(document, location.origin, "G3n!")).toBe(false);
  });
});

describe("pageFields", () => {
  it("says what the page has to fill", () => {
    page(`<form><input type="text" autocomplete="one-time-code"></form>`);
    expect(pageFields(document)).toEqual({
      login: false,
      password: false,
      totp: true,
      newPassword: false,
      payment: false,
    });

    // A sign-up's: no login to fill there.
    page(`<form><input type="email"><input type="password" autocomplete="new-password"></form>`);
    expect(pageFields(document)).toEqual({
      login: false,
      password: false,
      totp: false,
      newPassword: true,
      payment: false,
    });

    page(`<form><input autocomplete="cc-number"><input autocomplete="cc-csc"></form>`);
    expect(pageFields(document).payment).toBe(true);
  });

  it("treats a guest checkout with an email field as a payment shortcut target, not a sign-in", () => {
    page(`
      <form>
        <input type="email" name="email" autocomplete="email">
        <input autocomplete="cc-number">
        <input autocomplete="cc-csc">
      </form>`);
    const guestCheckout = pageFields(document);
    expect(guestCheckout).toEqual({
      login: true,
      password: false,
      totp: false,
      newPassword: false,
      payment: true,
    });
    expect(isPaymentShortcut(guestCheckout)).toBe(true);

    page(`
      <form>
        <input type="email" name="email">
        <input type="password">
        <input autocomplete="cc-number">
      </form>`);
    expect(isPaymentShortcut(pageFields(document))).toBe(false);
  });
});

/** Puts `html` in an open shadow root of a `<sign-in-form>` web component on the page. */
function component(html: string, around = ""): ShadowRoot {
  document.body.innerHTML = around || "<sign-in-form></sign-in-form>";
  const host = document.querySelector("sign-in-form")!;
  const root = host.attachShadow({ mode: "open" });
  root.innerHTML = html;
  return root;
}

describe("sign-in forms in web components", () => {
  it("finds a login form in an open shadow root", () => {
    const root = component(`
      <form>
        <input id="user" type="email" autocomplete="username">
        <input id="pass" type="password">
      </form>`);

    const fields = findLoginFields(document);

    expect(fields?.username).toBe(root.getElementById("user"));
    expect(fields?.password).toBe(root.getElementById("pass"));
  });

  it("finds a login form in shadow roots nested in shadow roots", () => {
    const outer = component(`<div><login-box></login-box></div>`);
    const inner = outer.querySelector("login-box")!.attachShadow({ mode: "open" });
    inner.innerHTML = `<input id="user" type="text"><input id="pass" type="password">`;

    const fields = findLoginFields(document);

    expect(fields?.username).toBe(inner.getElementById("user"));
    expect(fields?.password).toBe(inner.getElementById("pass"));
  });

  it("takes a username in the page before a password in a shadow root after it", () => {
    const root = component(
      `<input id="pass" type="password">`,
      `<input id="user" type="text"><sign-in-form></sign-in-form>`,
    );
    // Each in a shadow root of its own, as design systems wrap every field.
    const fields = findLoginFields(document);

    expect(fields?.username).toBe(byId("user"));
    expect(fields?.password).toBe(root.getElementById("pass"));
  });

  it("can't see into a closed shadow root", () => {
    document.body.innerHTML = "<sign-in-form></sign-in-form>";
    const closed = document.querySelector("sign-in-form")!.attachShadow({ mode: "closed" });
    closed.innerHTML = `<input type="text"><input type="password">`;

    expect(findLoginFields(document)).toBeUndefined();
  });

  it("fills a login form in a shadow root, and the web component hears it", () => {
    const root = component(`<input id="user" type="text"><input id="pass" type="password">`);
    const heard: string[] = [];
    document
      .querySelector("sign-in-form")!
      .addEventListener("input", (event) => heard.push((event.composedPath()[0] as HTMLInputElement).id));

    expect(fillLogin(document, location.origin, alice)).toBe(true);

    expect((root.getElementById("user") as HTMLInputElement).value).toBe("alice");
    expect((root.getElementById("pass") as HTMLInputElement).value).toBe("s3cret");
    expect(heard).toEqual(["user", "pass"]);
  });

  it("finds a 2FA field and new password fields in shadow roots", () => {
    const root = component(`<input id="code" type="text" autocomplete="one-time-code">`);
    expect(findTotpFields(document)).toEqual([root.getElementById("code")]);

    const signUp = component(`
      <form>
        <input type="email">
        <input id="new" type="password" autocomplete="new-password">
      </form>`);
    expect(findNewPasswordFields(document)).toEqual([signUp.getElementById("new")]);
  });

  it("looks into a bounded number of shadow roots, so a huge page doesn't stall", () => {
    document.body.innerHTML = Array.from({ length: MAX_SHADOW_ROOTS + 5 }, () => "<x-box></x-box>").join("");
    const hosts = document.querySelectorAll("x-box");
    hosts.forEach((host) => (host.attachShadow({ mode: "open" }).innerHTML = "<span></span>"));
    hosts[hosts.length - 1]!.shadowRoot!.innerHTML = `<input type="text"><input type="password">`;

    expect(findLoginFields(document)).toBeUndefined();
  });
});

describe("the login form the user is in", () => {
  const twoForms = `
    <form id="header"><input id="h-user" type="text"><input id="h-pass" type="password"></form>
    <form id="main"><input id="m-user" type="email"><input id="m-pass" type="password"></form>`;

  it("is the first on the page when the user is in none", () => {
    page(twoForms);

    expect(findLoginFields(document)?.password).toBe(byId("h-pass"));
  });

  it("is the form of the field the user clicked, not the first on the page", () => {
    page(twoForms);

    expect(findLoginFields(document, byId("m-user"))).toMatchObject({
      username: byId("m-user"),
      password: byId("m-pass"),
    });
    expect(findLoginFields(document, byId("m-pass"))?.username).toBe(byId("m-user"));
  });

  it("is filled there, leaving the first form alone", () => {
    page(twoForms);

    expect(fillLogin(document, location.origin, alice, byId("m-pass"))).toBe(true);

    expect(byId("m-user").value).toBe("alice");
    expect(byId("h-user").value).toBe("");
    expect(byId("h-pass").value).toBe("");
  });

  it("is the first step of a sign-in the user is in, though another form has a password", () => {
    page(`
      <form><input id="h-user" type="text"><input id="h-pass" type="password"></form>
      <form><input id="email" type="email" name="identifier"></form>`);

    expect(findLoginFields(document, byId("email"))).toEqual({
      username: byId("email"),
      submitUrl: expect.any(String),
    });
  });

  it("is a form marked as signing in before an unmarked one", () => {
    page(`
      <form><input id="a" type="password"></form>
      <form><input id="b" type="password" autocomplete="current-password"></form>`);

    expect(findLoginFields(document)?.password).toBe(byId("b"));
  });

  it("is none on a sign-up page, rather than its new password fields", () => {
    page(`
      <form>
        <input id="email" type="email" autocomplete="username">
        <input id="new" type="password" autocomplete="new-password">
      </form>`);

    expect(findLoginFields(document)).toBeUndefined();
    expect(findLoginFields(document, byId("email"))).toBeUndefined();
    expect(fillLogin(document, location.origin, alice)).toBe(false);
    expect(byId("new").value).toBe("");
  });

  it("is still a password change form's current password", () => {
    page(`
      <form>
        <input id="current" type="password" autocomplete="current-password">
        <input id="new" type="password" autocomplete="new-password">
      </form>`);

    expect(findLoginFields(document)?.password).toBe(byId("current"));
  });
});
