// The mock's TOTP commands, with QR codes read from pictures and drawn for a secret.

import type { Commands } from "@/api/backend";
import type { TotpSetup } from "@/bindings";
import { command, MockError } from "../command";
import type { MockContext } from "../context";
import type { MockTotp } from "../data";
import { keepHistory } from "../model";

/** A TOTP code that changes every period, as a real one does (not RFC 6238). */
export function totpCode(totp: MockTotp, at = Date.now() / 1000) {
  const step = (counter: number) => {
    let hash = 2166136261;
    for (const char of `${totp.secret}:${counter}`) {
      hash = Math.imul(hash ^ char.charCodeAt(0), 16777619) >>> 0;
    }
    return String(hash % 10 ** totp.digits).padStart(totp.digits, "0");
  };
  const counter = Math.floor(at / totp.period);
  return { code: step(counter), next: step(counter + 1), remaining: totp.period - (Math.floor(at) % totp.period), period: totp.period };
}

/** A made-up QR code for the mock's TOTPs: finder patterns in three corners, and modules picked
 * from the secret, so each Entry's looks its own. Not a code a phone can read. */
function mockQr(secret: string): { size: number; path: string } {
  const size = 29;
  let seed = [...secret].reduce((hash, char) => (hash * 31 + char.charCodeAt(0)) >>> 0, 7);
  const random = () => ((seed = (seed * 1103515245 + 12345) >>> 0) >>> 16) & 1;
  const finder = (x: number, y: number) => {
    for (const [cx, cy] of [[0, 0], [size - 7, 0], [0, size - 7]] as const) {
      const dx = x - cx, dy = y - cy;
      if (dx >= 0 && dx < 7 && dy >= 0 && dy < 7) {
        return dx === 0 || dx === 6 || dy === 0 || dy === 6 || (dx >= 2 && dx <= 4 && dy >= 2 && dy <= 4);
      }
      if (dx >= -1 && dx <= 7 && dy >= -1 && dy <= 7) return false;
    }
    return null;
  };
  let path = "";
  for (let y = 0; y < size; y++) {
    for (let x = 0; x < size; x++) {
      const fixed = finder(x, y);
      if (fixed ?? random() === 1) path += `M${x} ${y}h1v1h-1z`;
    }
  }
  return { size, path };
}

/** The mock's otpauth:// URI for a QR code's picture: a made-up account's. */
const MOCK_QR_URI = "otpauth://totp/Example:ada@example.com?secret=JBSWY3DPEHPK3PXP&issuer=Example";

function parseTotp(setup: TotpSetup): MockTotp {
  const text = setup.secretOrUri.trim();
  if (!text) throw new MockError("invalid", "Enter the secret key or otpauth:// URI.");
  if (/^otpauth:\/\//i.test(text)) {
    let url: URL;
    try {
      url = new URL(text);
    } catch {
      throw new MockError("invalid", "This isn't an otpauth://totp/ URI.");
    }
    if (url.host.toLowerCase() !== "totp") throw new MockError("invalid", "This isn't an otpauth://totp/ URI.");
    const secret = url.searchParams.get("secret");
    if (!secret) throw new MockError("invalid", "Enter the secret key or otpauth:// URI.");
    const algorithm = (url.searchParams.get("algorithm") ?? "sha1").toLowerCase().replace("-", "");
    return {
      secret,
      algorithm: algorithm === "sha256" || algorithm === "sha512" ? algorithm : "sha1",
      digits: Number(url.searchParams.get("digits") ?? 6),
      period: Number(url.searchParams.get("period") ?? 30),
    };
  }
  if (!/^[A-Za-z2-7\s-]+=*$/.test(text)) {
    throw new MockError("invalid", "The secret key isn't valid: use the letters A–Z and digits 2–7.");
  }
  const digits = setup.digits.trim() ? Number(setup.digits) : 6;
  const period = setup.period.trim() ? Number(setup.period) : 30;
  if (!Number.isInteger(digits) || digits < 1 || digits > 10) throw new MockError("invalid", "A code has 1 to 10 digits.");
  if (!Number.isInteger(period) || period < 1 || period > 86400) throw new MockError("invalid", "The period is 1 to 86400 seconds.");
  return { secret: text.replace(/[\s-]/g, "").toUpperCase(), algorithm: setup.algorithm, digits, period };
}

/** The TOTP commands, over the mock's shared state. */
export function totpCommands(ctx: MockContext) {
  const { entryOf, edited, takeDrop, scheduleCopy } = ctx;

  return {
    getTotpCode: command((id, entryId) => {
      const totp = entryOf(id, entryId)[1].totp;
      return totp && totpCode(totp);
    }),
    revealTotpSetup: command((id, entryId) => {
      const totp = entryOf(id, entryId)[1].totp;
      return totp && { secretOrUri: totp.secret, algorithm: totp.algorithm, digits: String(totp.digits), period: String(totp.period) };
    }),
    previewTotp: command((setup: TotpSetup) => totpCode(parseTotp(setup))),
    setTotp: command((id, entryId, setup) => {
      const [v, e] = entryOf(id, entryId);
      const totp = parseTotp(setup);
      keepHistory(e);
      e.totp = totp;
      edited(v);
      return null;
    }),
    removeTotp: command((id, entryId) => {
      const [v, e] = entryOf(id, entryId);
      keepHistory(e);
      e.totp = null;
      edited(v);
      return null;
    }),
    showTotpQr: command((id, entryId) => {
      const totp = entryOf(id, entryId)[1].totp;
      if (!totp) throw new MockError("notFound", "This Entry has no TOTP.");
      return mockQr(totp.secret);
    }),
    copyTotpSecret: command((id, entryId, part) => {
      const [, e] = entryOf(id, entryId);
      if (!e.totp) throw new MockError("notFound", "This Entry has no TOTP.");
      return scheduleCopy(part === "secret" ? e.totp.secret : `otpauth://totp/${encodeURIComponent(e.title)}?secret=${e.totp.secret}`);
    }),
    readTotpQrPicture: command((picture: string) => {
      if (!picture) throw new MockError("invalid", "That isn't a picture keefast can read: use a PNG, JPEG, GIF, BMP or WebP.");
      return MOCK_QR_URI;
    }),
    readDroppedTotpQr: command((drop: number) => {
      const [name] = takeDrop(drop);
      if (!name || !/\.(png|jpe?g|gif|bmp|webp)$/i.test(name)) {
        throw new MockError("invalid", "That isn't a picture keefast can read: use a PNG, JPEG, GIF, BMP or WebP.");
      }
      if (/blank|noqr/i.test(name)) throw new MockError("invalid", "No QR code was found in that picture. Try a sharper or larger one.");
      return MOCK_QR_URI;
    }),
    pickTotpQrPicture: command(() => MOCK_QR_URI),
  } satisfies Partial<Commands>;
}
