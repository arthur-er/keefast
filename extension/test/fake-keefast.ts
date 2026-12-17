// A fake keefast behind the native host: it answers the KeePassXC-Browser protocol the way
// keefast does, so the client can be tested without a browser or the app.
import nacl from "tweetnacl";
import { decodeBase64, encodeBase64, incrementNonce } from "../src/crypto";
import type { CopyableField, Entry, NativePort } from "../src/keefast";

type Message = Record<string, unknown>;

/** An Entry as keefast has it, with the current code of its TOTP if it has one. */
export type FakeEntry = Omit<Entry, "hasTotp" | "group"> & {
  totp?: string;
  group?: string;
  /** The Entry's URL, as search results carry it. */
  url?: string;
};

/** The name keefast shows the first Vault by, which search results carry. */
export const FIRST_VAULT = "Personal";

/** An Entry with a Card: its values by `autocomplete` token, and the hosts it is denied. */
export interface FakeCard {
  uuid: string;
  name: string;
  group?: string;
  values: Record<string, string>;
  denied?: string[];
}

/** A Vault open in keefast besides the first, with its own hash, Pairings and Entries. */
export interface FakeVault {
  hash: string;
  /** Pairings as name and identification key. */
  pairings: Map<string, string>;
  /** Entries by site host. */
  entries: Map<string, FakeEntry[]>;
}

export class FakeKeefast {
  running = true;
  locked = false;
  /** The first open Vault's Pairings, as name and identification key. */
  pairings = new Map<string, string>();
  /** The first open Vault's Entries, by site host. */
  entries = new Map<string, FakeEntry[]>();
  /** The Vaults open after the first. */
  otherVaults: FakeVault[] = [];
  /**
   * The Vault keefast shows, which it deals with the browser in: 0 for the first, else one more
   * than its place in `otherVaults`.
   */
  shownVault = 0;
  /** The password the generator makes, or undefined when its settings can't make one. */
  generated: string | undefined = "G3nerated!";
  /** The name the user gives the next Pairing, or undefined to deny it. */
  pairingName: string | undefined = "Chromium";
  /** Breaks the nonce of replies, as an impostor would. */
  wrongNonce = false;
  /** Seals replies that aren't JSON. */
  garbled = false;
  /** Holds `get-logins` replies until released, as the Access decision prompt does. */
  holdLogins = false;
  /** Whether the user saves the logins `set-login` sends, rather than turning them down. */
  savesLogins = true;
  /** The logins the user saved. */
  saved: Message[] = [];
  /** The Entries the user picked in the command palette, with whether to add the site. */
  picked: { uuid: string; url: string; addUrl: boolean }[] = [];
  /** The Entries with a Card, which fill payment forms. */
  cards: FakeCard[] = [];
  /** The Cards given to fill a form, with the page and the frame they were given for. */
  filledForms: { uuid: string; url: string; frameUrl: string }[] = [];
  /** The fields keefast copied to the clipboard itself, for the context menu. */
  copied: { uuid: string; field: CopyableField; value: string }[] = [];
  /** The generated passwords keefast copied to the clipboard itself (`keefast-copy-generated`). */
  copiedGenerated: string[] = [];
  /** How many times keefast came to the front for the extension (`keefast-focus-app`). */
  focused = 0;
  connections = 0;
  received: Message[] = [];
  private held: (() => void)[] = [];
  /** The connections still open, to tell them keefast's news or end them. */
  private open = new Set<{ broadcast(action: string): void; close(): void }>();

  connect = (): NativePort => {
    this.connections += 1;
    const keys = nacl.box.keyPair();
    let clientKey: Uint8Array | undefined;
    /** The Pairings this connection proved with `test-associate`, as keefast requires. */
    const proven = new Set<string>();
    /** The Entries given for a site on this connection, whose TOTP keefast gives. */
    const given = new Set<string>();
    /** The passwords the generator made on this connection, which keefast may copy. */
    const generatedHere = new Set<string>();
    const messageListeners: ((message: object) => void)[] = [];
    const disconnectListeners: (() => void)[] = [];
    let open = true;
    const close = () => {
      this.open.delete(connection);
      if (open) {
        open = false;
        disconnectListeners.forEach((listener) => listener());
      }
    };
    const reply = (message: object) => {
      queueMicrotask(() => open && messageListeners.forEach((listener) => listener(message)));
    };
    const connection = {
      // keefast's news answers no request: no requestID, and nothing encrypted.
      broadcast: (action: string) => reply({ action }),
      close: () => close(),
    };
    this.open.add(connection);
    const encrypted = (request: Message, fields: Message) => {
      const nonce = incrementNonce(decodeBase64(request.nonce as string));
      if (this.wrongNonce) nonce[0] = (nonce[0]! + 7) % 256;
      const message = { ...fields, success: "true", nonce: encodeBase64(nonce), version: "2.7.10" };
      const sealed = nacl.box(
        new TextEncoder().encode(this.garbled ? "not json" : JSON.stringify(message)),
        nonce,
        clientKey!,
        keys.secretKey,
      );
      return {
        action: request.action,
        message: encodeBase64(sealed),
        nonce: encodeBase64(nonce),
        requestID: request.requestID,
      };
    };
    const error = (request: Message, code: number) => ({
      action: request.action,
      errorCode: String(code),
      error: `error ${code}`,
      requestID: request.requestID,
    });

    const handle = (request: Message) => {
      if (!this.running) {
        reply(error(request, 5));
        queueMicrotask(close);
        return;
      }
      if (request.action === "change-public-keys") {
        clientKey = decodeBase64(request.publicKey as string);
        this.received.push(request);
        const nonce = incrementNonce(decodeBase64(request.nonce as string));
        reply({
          action: "change-public-keys",
          publicKey: encodeBase64(keys.publicKey),
          nonce: encodeBase64(nonce),
          success: "true",
          requestID: request.requestID,
        });
        return;
      }
      const opened = nacl.box.open(
        decodeBase64(request.message as string),
        decodeBase64(request.nonce as string),
        clientKey!,
        keys.secretKey,
      );
      const message = JSON.parse(new TextDecoder().decode(opened!)) as Message;
      this.received.push(message);
      if (message.action === "keefast-focus-app") {
        // Answered while every Vault is locked: it is how the user gets to unlock keefast.
        this.focused += 1;
        reply(encrypted(request, {}));
        return;
      }
      if (this.locked) {
        reply(error(request, 1));
        return;
      }
      switch (message.action) {
        case "get-databasehash":
          reply(encrypted(request, { hash: this.shown().hash }));
          return;
        case "associate": {
          const name = this.pairingName;
          if (name === undefined) {
            reply(error(request, 6));
            return;
          }
          const vault = this.shown();
          vault.pairings.set(name, message.idKey as string);
          reply(encrypted(request, { hash: vault.hash, id: name }));
          return;
        }
        case "test-associate": {
          // As keefast does, the Vault it shows first, else the first open that knows it.
          const vault = [this.shown(), ...this.vaults()].find(
            ({ pairings }) => pairings.get(message.id as string) === message.key,
          );
          if (vault) proven.add(message.id as string);
          reply(
            vault ? encrypted(request, { hash: vault.hash, id: message.id }) : error(request, 8),
          );
          return;
        }
        case "get-logins": {
          const keys = message.keys as { id: string; key: string }[];
          const host = new URL(message.url as string).host;
          // Only the Vaults the extension is paired with.
          const entries = this.vaults()
            .filter(({ pairings }) => keys.some(({ id, key }) => pairings.get(id) === key))
            .flatMap((vault) => vault.entries.get(host) ?? []);
          const answer = () => {
            entries.forEach(({ uuid }) => given.add(uuid));
            reply(
              entries.length === 0
                ? error(request, 15)
                : encrypted(request, {
                    count: entries.length,
                    entries: entries.map(({ uuid, name, username, password, totp, group }) => ({
                      login: username,
                      name,
                      password,
                      uuid,
                      group: group ?? "Passwords",
                      ...(totp === undefined ? {} : { totp }),
                    })),
                    hash: "vault-hash",
                    id: "",
                  }),
            );
          };
          if (this.holdLogins) this.held.push(answer);
          else answer();
          return;
        }
        case "set-login": {
          if (proven.size === 0) {
            reply(error(request, 8));
          } else if (!this.savesLogins) {
            reply(error(request, 6));
          } else {
            this.saved.push(message);
            reply(encrypted(request, { count: null, entries: null, error: "success" }));
          }
          return;
        }
        case "get-totp": {
          // The Entry as it is now: its code changes, and it may no longer be for the site.
          const uuid = message.uuid as string;
          const entry = [...this.entries.values()].flat().find((entry) => entry.uuid === uuid);
          reply(encrypted(request, { totp: (given.has(uuid) && entry?.totp) || "" }));
          return;
        }
        case "keefast-search-entries": {
          const keys = message.keys as { id: string; key: string }[];
          const paired = keys.some(({ id, key }) => this.pairings.get(id) === key);
          const query = String(message.query).trim().toLowerCase();
          if (message.form !== undefined) {
            const host = new URL(message.url as string).host;
            const cards =
              !paired || message.form !== "payment"
                ? []
                : this.cards.filter(
                    ({ name, denied }) =>
                      name.toLowerCase().includes(query) && !denied?.includes(host),
                  );
            reply(
              encrypted(request, {
                count: cards.length,
                entries: cards.map(({ uuid, name, group }) => ({
                  uuid,
                  name,
                  login: "",
                  url: "",
                  group: group ?? "",
                  hasTotp: false,
                })),
              }),
            );
            return;
          }
          const found =
            !paired || query === ""
              ? []
              : this.allEntries().filter(({ name, username }) =>
                  `${name} ${username}`.toLowerCase().includes(query),
                );
          reply(
            encrypted(request, {
              count: found.length,
              entries: found.map(({ uuid, name, username, totp, group, url }) => ({
                uuid,
                name,
                login: username,
                url: url ?? "",
                group: group ?? "",
                vault: FIRST_VAULT,
                hasTotp: totp !== undefined,
              })),
            }),
          );
          return;
        }
        case "keefast-pick-entry": {
          const keys = message.keys as { id: string; key: string }[];
          const paired = keys.some(({ id, key }) => this.pairings.get(id) === key);
          const uuid = message.uuid as string;
          const entry = paired ? this.allEntries().find((entry) => entry.uuid === uuid) : undefined;
          if (!entry) {
            reply(error(request, 15));
            return;
          }
          this.picked.push({ uuid, url: message.url as string, addUrl: message.addUrl === true });
          given.add(uuid);
          reply(
            encrypted(request, {
              count: 1,
              entries: [
                {
                  login: entry.username,
                  name: entry.name,
                  password: entry.password,
                  uuid,
                  group: entry.group ?? "Passwords",
                  ...(entry.totp === undefined ? {} : { totp: entry.totp }),
                },
              ],
              hash: "vault-hash",
              id: "",
            }),
          );
          return;
        }
        case "keefast-fill-form": {
          const keys = message.keys as { id: string; key: string }[];
          const paired = keys.some(({ id, key }) => this.pairings.get(id) === key);
          const hosts = [message.url, message.frameUrl].map((url) => new URL(url as string).host);
          const card = this.cards.find(
            ({ uuid, denied }) =>
              uuid === message.uuid && !hosts.some((host) => denied?.includes(host)),
          );
          if (!paired || message.form !== "payment" || !card) {
            reply(error(request, 15));
            return;
          }
          this.filledForms.push({
            uuid: card.uuid,
            url: message.url as string,
            frameUrl: message.frameUrl as string,
          });
          reply(
            encrypted(request, {
              uuid: card.uuid,
              name: card.name,
              form: "payment",
              fields: Object.entries(card.values).map(([autocomplete, value]) => ({
                autocomplete,
                value,
              })),
              hash: "vault-hash",
              id: "",
            }),
          );
          return;
        }
        case "keefast-copy-field": {
          // Only from an Entry the site may have: one of its own, or one picked for it.
          const keys = message.keys as { id: string; key: string }[];
          const paired = keys.some(({ id, key }) => this.pairings.get(id) === key);
          const uuid = message.uuid as string;
          const field = message.field as CopyableField;
          // Naming no site, from any Entry a search could find.
          const host = message.url === undefined ? undefined : new URL(message.url as string).host;
          const pickedHere = this.picked.some(
            (pick) => pick.uuid === uuid && new URL(pick.url).host === host,
          );
          const reachable =
            host === undefined
              ? this.allEntries()
              : [...(this.entries.get(host) ?? []), ...(pickedHere ? this.allEntries() : [])];
          const entry = paired ? reachable.find((entry) => entry.uuid === uuid) : undefined;
          if (!entry) {
            reply(error(request, 15));
            return;
          }
          const value =
            field === "username"
              ? entry.username
              : field === "password"
                ? entry.password
                : (entry.totp ?? "");
          if (value !== "") this.copied.push({ uuid, field, value });
          reply(encrypted(request, { copied: value !== "" }));
          return;
        }
        case "lock-database": {
          // Only from an extension that proved a Pairing on this connection.
          if (proven.size === 0) {
            reply(error(request, 8));
            return;
          }
          reply(encrypted(request, {}));
          queueMicrotask(() => this.lock());
          return;
        }
        case "generate-password":
          if (this.generated !== undefined) generatedHere.add(this.generated);
          reply(
            this.generated === undefined
              ? error(request, 6)
              : encrypted(request, { password: this.generated }),
          );
          return;
        case "keefast-generate-password": {
          // A password that says what it was asked for.
          if (this.generated === undefined) {
            reply(error(request, 6));
            return;
          }
          const length = typeof message.length === "number" ? message.length : undefined;
          const symbols = message.symbols === false ? "" : "!";
          const password = `${this.generated.replace("!", "")}${symbols}`.padEnd(length ?? 0, "x");
          generatedHere.add(password);
          reply(encrypted(request, { password }));
          return;
        }
        case "keefast-copy-generated": {
          // Only a password made here, for an extension that proved a Pairing here.
          const password = message.password as string;
          if (proven.size === 0) {
            reply(error(request, 8));
          } else if (!generatedHere.has(password)) {
            reply(error(request, 15));
          } else {
            this.copiedGenerated.push(password);
            reply(encrypted(request, { copied: true }));
          }
          return;
        }
        default:
          reply(error(request, 12));
      }
    };

    return {
      postMessage: (message) => queueMicrotask(() => open && handle(message as Message)),
      onMessage: (listener) => messageListeners.push(listener),
      onDisconnect: (listener) => disconnectListeners.push(listener),
      disconnect: () => {
        open = false;
        this.open.delete(connection);
      },
    };
  };

  private allEntries(): FakeEntry[] {
    return [...this.entries.values()].flat();
  }

  /** The open Vaults, the first first. */
  private vaults(): FakeVault[] {
    const first = { hash: "vault-hash", pairings: this.pairings, entries: this.entries };
    return [first, ...this.otherVaults];
  }

  /** The Vault keefast shows. */
  private shown(): FakeVault {
    return this.vaults()[this.shownVault]!;
  }

  /** Locks every Vault, and tells every extension connected, as keefast does. */
  lock(): void {
    this.locked = true;
    this.announce("database-locked");
  }

  /** Unlocks the Vaults, and tells every extension connected. */
  unlock(): void {
    this.locked = false;
    this.announce("database-unlocked");
  }

  /** Sends every extension connected a message that answers no request. */
  announce(action: string): void {
    this.open.forEach((connection) => connection.broadcast(action));
  }

  /** Ends every connection, as the native host going away does. */
  disconnectAll(): void {
    [...this.open].forEach((connection) => connection.close());
  }

  /** Answers the held `get-logins` requests. */
  release(): void {
    this.held.splice(0).forEach((answer) => answer());
  }
}
