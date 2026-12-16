// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from "vitest";
import {
  captureContextTarget,
  fillNewPasswordTargeted,
  fillPasswordOnly,
  fillTotpTargeted,
  fillUsernameOnly,
} from "../src/target-fill";

function page(html: string): void {
  document.body.innerHTML = html;
}

const byId = (id: string) => document.getElementById(id) as HTMLInputElement;

beforeEach(() => {
  document.head.innerHTML = "";
  document.body.innerHTML = "";
  globalThis.keefastContextTarget = undefined;
});

describe("fillUsernameOnly", () => {
  it("fills the right-clicked text input directly without touching the password field", () => {
    page(`
      <form>
        <input id="custom" type="text" name="acct">
        <input id="user" type="email" autocomplete="username">
        <input id="pass" type="password" autocomplete="current-password">
      </form>`);

    expect(fillUsernameOnly(document, location.origin, "alice", byId("custom"))).toBe(true);
    expect(byId("custom").value).toBe("alice");
    expect(byId("user").value).toBe("");
    expect(byId("pass").value).toBe("");
  });

  it("falls back to the detected username field when no suitable target was right-clicked", () => {
    page(`
      <form>
        <input id="user" type="email" autocomplete="username">
        <input id="pass" type="password" autocomplete="current-password">
      </form>`);

    // Right-clicking the password input falls back to the detected username field.
    expect(fillUsernameOnly(document, location.origin, "alice", byId("pass"))).toBe(true);
    expect(byId("user").value).toBe("alice");
    expect(byId("pass").value).toBe("");
  });

  it("refuses to fill when the page navigated to another origin", () => {
    page(`<input id="user" type="email" autocomplete="username">`);

    expect(fillUsernameOnly(document, "https://other.test", "alice", byId("user"))).toBe(false);
    expect(byId("user").value).toBe("");
  });
});

describe("fillPasswordOnly", () => {
  it("fills the right-clicked password input without touching the username field", () => {
    page(`
      <form>
        <input id="user" type="email" autocomplete="username">
        <input id="pass" type="password" autocomplete="current-password">
      </form>`);

    expect(fillPasswordOnly(document, location.origin, "s3cret", byId("pass"))).toBe(true);
    expect(byId("pass").value).toBe("s3cret");
    expect(byId("user").value).toBe("");
  });

  it("falls back to the detected password field when target is absent", () => {
    page(`
      <form>
        <input id="user" type="email" autocomplete="username">
        <input id="pass" type="password" autocomplete="current-password">
      </form>`);

    expect(fillPasswordOnly(document, location.origin, "s3cret")).toBe(true);
    expect(byId("pass").value).toBe("s3cret");
  });
});

describe("fillTotpTargeted", () => {
  it("fills an unrecognized right-clicked input directly with the TOTP code", () => {
    page(`<input id="mystery" type="text" name="answer">`);

    expect(fillTotpTargeted(document, location.origin, "123456", byId("mystery"))).toBe(true);
    expect(byId("mystery").value).toBe("123456");
  });

  it("fills all split-digit OTP fields when one box of the group is right-clicked", () => {
    page(`
      <form>
        <p>Enter verification code</p>
        <div>
          <input id="d0" type="text" maxlength="1">
          <input id="d1" type="text" maxlength="1">
          <input id="d2" type="text" maxlength="1">
          <input id="d3" type="text" maxlength="1">
          <input id="d4" type="text" maxlength="1">
          <input id="d5" type="text" maxlength="1">
        </div>
      </form>`);

    expect(fillTotpTargeted(document, location.origin, "654321", byId("d2"))).toBe(true);
    expect(["d0", "d1", "d2", "d3", "d4", "d5"].map((id) => byId(id).value).join("")).toBe(
      "654321",
    );
  });

  it("falls back to the detected TOTP field when no target was right-clicked", () => {
    page(`<input id="code" type="text" autocomplete="one-time-code">`);

    expect(fillTotpTargeted(document, location.origin, "123456")).toBe(true);
    expect(byId("code").value).toBe("123456");
  });

  it("does not fill a hidden or disabled target input", () => {
    page(`<input id="hidden" type="text" style="display: none"><input id="disabled" type="text" disabled>`);

    expect(fillTotpTargeted(document, location.origin, "123456", byId("hidden"))).toBe(false);
    expect(fillTotpTargeted(document, location.origin, "123456", byId("disabled"))).toBe(false);
  });
});

describe("fillNewPasswordTargeted", () => {
  it("fills both new-password fields when right-clicking one of them", () => {
    page(`
      <form>
        <input id="new" type="password" autocomplete="new-password">
        <input id="confirm" type="password" autocomplete="new-password">
      </form>`);

    expect(fillNewPasswordTargeted(document, location.origin, "G3nerated!", byId("new"))).toBe(
      true,
    );
    expect(byId("new").value).toBe("G3nerated!");
    expect(byId("confirm").value).toBe("G3nerated!");
  });

  it("fills a targeted unrecognized password input when no new-password fields are detected", () => {
    page(`<input id="pw" type="password" name="pw">`);

    expect(fillNewPasswordTargeted(document, location.origin, "G3nerated!", byId("pw"))).toBe(true);
    expect(byId("pw").value).toBe("G3nerated!");
  });
});

describe("captureContextTarget", () => {
  it("returns the focused fillable input when no contextmenu target was recorded", () => {
    page(`<input id="otp" type="text">`);
    byId("otp").focus();

    expect(captureContextTarget(document)).toBe(byId("otp"));
  });

  it("prefers the remembered right-clicked input over activeElement", () => {
    page(`<input id="a" type="text"><input id="b" type="text">`);
    byId("a").focus();

    expect(captureContextTarget(document, byId("b"))).toBe(byId("b"));
  });
});
