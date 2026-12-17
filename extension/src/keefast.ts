// Talking to the running keefast app through its native host, in the KeePassXC-Browser
// protocol (ADR 0003). The extension holds no secrets of its own (ADR 0001): it never asks for
// a master password, and only asks keefast for an Entry when the user wants to fill it. It hears
// keefast's news unasked, a Vault locking or unlocking, and the connection ending, as events.
import nacl from "tweetnacl";
import { decodeBase64, encodeBase64, incrementNonce, randomNonce } from "./crypto";
import { type CardValues, PAYMENT_TOKENS, type PaymentToken } from "./payment";

/** The native-messaging host keefast registers, under KeePassXC-Browser's name. */
export const HOST_NAME = "org.keepassxc.keepassxc_browser";

/** A connection to the native host, as `chrome.runtime.connectNative` gives one. */
export interface NativePort {
  postMessage(message: object): void;
  onMessage(listener: (message: object) => void): void;
  /** Called once the host has gone: it exited, or isn't installed. */
  onDisconnect(listener: () => void): void;
  disconnect(): void;
}

/** A Pairing with one Vault, as the extension remembers it. */
export interface Pairing {
  /** The name the user gave the Pairing in keefast. */
  id: string;
  /** The identification public key the extension proves itself with, Base64-encoded. */
  key: string;
}

/** Where the extension remembers its Pairings. */
export interface PairingStore {
  load(): Promise<Pairing[]>;
  save(pairings: Pairing[]): Promise<void>;
}

/** An Entry keefast gave for a site. */
export interface Entry {
  uuid: string;
  /** The Entry's title. */
  name: string;
  username: string;
  password: string;
  /** Whether the Entry has TOTP, whose code {@link KeefastClient.totp} gets. */
  hasTotp: boolean;
  /** The name of the Group the Entry is in. */
  group: string;
}

/** An Entry the user picked in the command palette, with its current TOTP code if it has one. */
export interface PickedEntry extends Entry {
  totp?: string;
}

/** An Entry the command palette found searching the paired Vaults: never its password. */
export interface FoundEntry {
  uuid: string;
  /** The Entry's title. */
  name: string;
  username: string;
  /** The Entry's URL, as the user wrote it. */
  url: string;
  /** The Groups from the top of its Vault down to the Entry's, as in `Work / Email`. */
  group: string;
  /** The name of the Vault the Entry is in, as keefast shows it; empty when keefast doesn't say. */
  vault: string;
  hasTotp: boolean;
}

/** The kinds of form other than logins that keefast's Plugins fill (ADR 0010). */
export type FormKind = "payment";

/** What the palette's generator overrides of the user's generator settings, for one password. */
export interface GeneratorOverrides {
  length?: number;
  symbols?: boolean;
}

/** The fields of an Entry keefast copies to the clipboard for the context menu. */
export type CopyableField = "username" | "password" | "totp";

/** An Entry the user picked to fill a form: its title, and its values by `autocomplete` token. */
export interface FormEntry {
  uuid: string;
  name: string;
  values: CardValues;
}

/** A login the user submitted, for keefast to save. */
export interface CapturedLogin {
  /** The page it was submitted on. */
  url: string;
  /** Where its form submitted to. */
  submitUrl?: string;
  username: string;
  password: string;
  /** The Entry it updates, when the extension knows which. */
  uuid?: string;
}

/** Whether the extension can fill sign-in forms, and what stands in the way. */
export type Status = "not-running" | "locked" | "unpaired" | "paired";

/** The {@link Status}, and whether Pair would pair one more Vault. */
export interface PairingStatus {
  status: Status;
  /**
   * Whether the Vault keefast deals with the browser in, the one it shows, isn't paired with the
   * extension: Pair pairs that Vault, and the Vaults already paired keep filling.
   */
  unpairedVault: boolean;
}

export type FailureReason = "not-running" | "locked" | "denied" | "failed";

/**
 * What the client tells its listeners: keefast said, unasked, that a Vault locked or unlocked;
 * the connection to keefast ended; or a request found out keefast's {@link Status}.
 */
export type KeefastEvent =
  | { type: "locked" }
  | { type: "unlocked" }
  | { type: "disconnected" }
  | { type: "status"; status: Status };

/** keefast's news, as KeePassXC broadcasts it with no `requestID`, and the event each is. */
const BROADCASTS = new Map<unknown, KeefastEvent>([
  ["database-locked", { type: "locked" }],
  ["database-unlocked", { type: "unlocked" }],
]);

export class KeefastError extends Error {
  constructor(
    readonly reason: FailureReason,
    message: string,
    /** The protocol's error code, when keefast answered with one. */
    readonly code?: string,
  ) {
    super(message);
    this.name = "KeefastError";
  }
}

const notRunning = () => new KeefastError("not-running", "keefast is not running");
const unanswered = () => new KeefastError("failed", "keefast's reply doesn't answer the request");

/** How long keefast has to answer a request that doesn't wait for the user. */
const ANSWER_TIMEOUT_MS = 10_000;

// The protocol's error codes, as KeePassXC numbers them.
const DATABASE_NOT_OPENED = "1";
const NOT_RUNNING = "5";
const ACTION_CANCELLED_OR_DENIED = "6";
const NO_LOGINS_FOUND = "15";

type Message = Record<string, unknown>;

interface Pending {
  resolve(reply: Message): void;
  reject(error: KeefastError): void;
}

/** One connection to the native host, with its session keys once exchanged. */
interface Session {
  port: NativePort;
  keys: nacl.BoxKeyPair;
  hostKey?: Uint8Array;
  pending: Map<string, Pending>;
}

export class KeefastClient {
  private session?: Session;
  /** The key exchange of the current session, which every request waits for. */
  private ready?: Promise<Session>;
  private readonly clientId = encodeBase64(nacl.randomBytes(24));
  private nextRequest = 0;
  private readonly listeners = new Set<(event: KeefastEvent) => void>();

  constructor(
    private readonly connect: () => NativePort,
    private readonly store: PairingStore,
  ) {}

  /** Calls `listener` with each {@link KeefastEvent} from now on, until the returned stop. */
  onEvent(listener: (event: KeefastEvent) => void): () => void {
    this.listeners.add(listener);
    return () => this.listeners.delete(listener);
  }

  /** Whether keefast is running, unlocked, and paired with the extension. */
  async status(): Promise<Status> {
    return this.told(await this.findStatus());
  }

  private async findStatus(): Promise<Status> {
    try {
      await this.checkUnlocked();
      return (await this.provenPairing()) ? "paired" : "unpaired";
    } catch (error) {
      return statusOf(error);
    }
  }

  /** Tells the listeners the status a request found, and gives it back. */
  private told(status: Status): Status {
    this.emit({ type: "status", status });
    return status;
  }

  /**
   * The {@link status}, and whether the Vault keefast shows is one the extension isn't paired
   * with, though it may be paired with others: with several Vaults open, the user pairs each in
   * turn. The extension learns only the Vault's hash, as `get-databasehash` gives anyone, and
   * nothing from it until it is paired (ADR 0005).
   */
  async pairingStatus(): Promise<PairingStatus> {
    const found = await this.findPairingStatus();
    this.told(found.status);
    return found;
  }

  private async findPairingStatus(): Promise<PairingStatus> {
    try {
      const shown = await this.checkUnlocked();
      let paired = false;
      for (const pairing of await this.store.load()) {
        const vault = await this.pairedVault(pairing);
        if (vault === undefined) continue;
        // Without the hashes, keefast's Vault can't be told from the paired ones: Pair isn't
        // offered again.
        if (vault === shown || vault === "" || shown === undefined) {
          return { status: "paired", unpairedVault: false };
        }
        paired = true;
      }
      return { status: paired ? "paired" : "unpaired", unpairedVault: true };
    } catch (error) {
      return { status: statusOf(error), unpairedVault: false };
    }
  }

  /**
   * Asks keefast to pair the extension with the Vault the user is looking at. keefast asks the
   * user to approve it and name it, so this waits for them.
   */
  async pair(): Promise<Pairing> {
    const idKey = encodeBase64(nacl.box.keyPair().publicKey);
    // The Pairing goes to the Vault keefast deals with the browser in, which this picks.
    await this.checkUnlocked();
    const session = await this.keyExchange();
    const reply = await this.sendEncrypted(
      "associate",
      { key: encodeBase64(session.keys.publicKey), idKey },
      { waitsForUser: true },
    );
    const pairing = { id: String(reply.id), key: idKey };
    // A Pairing's name is unique only within its Vault: another Vault's of the same name stays.
    await this.store.save([...(await this.store.load()), pairing]);
    this.told("paired");
    return pairing;
  }

  /**
   * The Entries for the page at `url`, whose form submits to `submitUrl`, from the Vaults the
   * extension is paired with. keefast may ask the user first, so this waits for them.
   */
  async entries(url: string, submitUrl?: string): Promise<Entry[]> {
    const pairings = await this.store.load();
    try {
      const reply = await this.sendEncrypted(
        "get-logins",
        {
          url,
          submitUrl: submitUrl ?? url,
          keys: pairings.map(({ id, key }) => ({ id, key })),
        },
        { waitsForUser: true },
      );
      return Array.isArray(reply.entries) ? reply.entries.map(toEntry) : [];
    } catch (error) {
      if (error instanceof KeefastError && error.code === NO_LOGINS_FOUND) return [];
      throw error;
    }
  }

  /**
   * The Entries in the paired Vaults matching `query`, best match first, for the user to pick
   * one for the page at `url` in the command palette. keefast's own protocol extension
   * (ADR 0007): it gives no passwords, and finds nothing for an empty query.
   */
  async search(url: string, submitUrl: string | undefined, query: string): Promise<FoundEntry[]> {
    const pairings = await this.store.load();
    const reply = await this.sendEncrypted("keefast-search-entries", {
      url,
      submitUrl: submitUrl ?? url,
      query,
      keys: pairings.map(({ id, key }) => ({ id, key })),
    });
    return Array.isArray(reply.entries) ? reply.entries.map(toFoundEntry) : [];
  }

  /**
   * The Entries in the paired Vaults matching `query`, for the popup on a tab with no site to
   * fill, such as a new tab page: naming no site, it leaves out no Entry for being denied one,
   * and reaches the same Vaults as {@link search}. It gives no passwords either.
   */
  async searchWithoutSite(query: string): Promise<FoundEntry[]> {
    const pairings = await this.store.load();
    const reply = await this.sendEncrypted("keefast-search-entries", {
      query,
      keys: pairings.map(({ id, key }) => ({ id, key })),
    });
    return Array.isArray(reply.entries) ? reply.entries.map(toFoundEntry) : [];
  }

  /**
   * The Entries in the paired Vaults with data that fills a `form`, such as a Card for a payment
   * form, matching `query`, for the user to pick one for the page at `url` in the command
   * palette. keefast's own protocol extension (ADR 0010): it gives none of their values, and an
   * empty query lists them all.
   */
  async searchForm(
    form: FormKind,
    url: string,
    submitUrl: string | undefined,
    query: string,
  ): Promise<FoundEntry[]> {
    const pairings = await this.store.load();
    const reply = await this.sendEncrypted("keefast-search-entries", {
      url,
      submitUrl: submitUrl ?? url,
      query,
      form,
      keys: pairings.map(({ id, key }) => ({ id, key })),
    });
    return Array.isArray(reply.entries) ? reply.entries.map(toFoundEntry) : [];
  }

  /**
   * The values the Entry `uuid` the user picked in the command palette fills a `form` with, on
   * the page at `url` whose form is in a frame at `frameUrl`. keefast remembers the pick as the
   * Entry's Access decision for both. None if keefast won't give it: the Entry is denied either,
   * or has nothing for the form.
   */
  async fillForm(
    form: FormKind,
    uuid: string,
    url: string,
    submitUrl: string | undefined,
    frameUrl: string,
  ): Promise<FormEntry | undefined> {
    const pairings = await this.store.load();
    try {
      const reply = await this.sendEncrypted("keefast-fill-form", {
        form,
        uuid,
        url,
        submitUrl: submitUrl ?? url,
        frameUrl,
        id: "",
        keys: pairings.map(({ id, key }) => ({ id, key })),
      });
      const values: CardValues = {};
      for (const field of Array.isArray(reply.fields) ? (reply.fields as Message[]) : []) {
        const token = String(field.autocomplete) as PaymentToken;
        if (PAYMENT_TOKENS.includes(token) && typeof field.value === "string") {
          values[token] = field.value;
        }
      }
      return { uuid: String(reply.uuid ?? uuid), name: String(reply.name ?? ""), values };
    } catch (error) {
      if (error instanceof KeefastError && error.code === NO_LOGINS_FOUND) return undefined;
      throw error;
    }
  }

  /**
   * Gives the page at `url` the Entry `uuid` the user picked in the command palette. keefast
   * remembers the pick as the Entry's Access decision for the site, and with `addUrl` adds the
   * site to the Entry's URLs. None if keefast no longer has the Entry for the extension.
   */
  async pick(
    uuid: string,
    url: string,
    submitUrl: string | undefined,
    addUrl: boolean,
  ): Promise<PickedEntry | undefined> {
    const pairings = await this.store.load();
    try {
      const reply = await this.sendEncrypted("keefast-pick-entry", {
        uuid,
        url,
        submitUrl: submitUrl ?? url,
        addUrl,
        id: "",
        keys: pairings.map(({ id, key }) => ({ id, key })),
      });
      const [entry] = Array.isArray(reply.entries) ? (reply.entries as Message[]) : [];
      if (!entry) return undefined;
      const totp = typeof entry.totp === "string" && entry.totp !== "" ? entry.totp : undefined;
      return { ...toEntry(entry), totp };
    } catch (error) {
      if (error instanceof KeefastError && error.code === NO_LOGINS_FOUND) return undefined;
      throw error;
    }
  }

  /**
   * Sends a login the user submitted to keefast, which asks the user where it goes, so this
   * waits for them. Says whether they saved it. keefast takes logins only from an extension
   * that proved a Pairing on this connection, so this proves one first.
   */
  async saveLogin({ url, submitUrl, username, password, uuid }: CapturedLogin): Promise<boolean> {
    const pairing = await this.provenPairing();
    if (!pairing) {
      throw new KeefastError("failed", "The extension isn't paired with an open Vault");
    }
    try {
      await this.sendEncrypted(
        "set-login",
        {
          url,
          submitUrl: submitUrl ?? url,
          id: pairing.id,
          login: username,
          password,
          uuid: uuid ?? "",
          // keefast lets the user choose the Group.
          group: "",
          groupUuid: "",
        },
        { waitsForUser: true },
      );
      return true;
    } catch (error) {
      if (error instanceof KeefastError && error.reason === "denied") return false;
      throw error;
    }
  }

  /**
   * The current TOTP code of an Entry keefast gave for a site on this connection, or none if
   * it has no TOTP or keefast didn't give it.
   */
  async totp(uuid: string): Promise<string | undefined> {
    const reply = await this.sendEncrypted("get-totp", { uuid });
    return typeof reply.totp === "string" && reply.totp !== "" ? reply.totp : undefined;
  }

  /**
   * Asks keefast to copy a field of the Entry `uuid` to the clipboard itself, for the page at
   * `url`: the copy brings the value neither here nor to the page, and keefast clears it after
   * its wait (ADR 0004). keefast copies only from an Entry the site may have, as filling it would.
   * Says whether it copied: not when the field is empty, nor when keefast won't give the Entry
   * to the site.
   */
  async copyField(
    uuid: string,
    field: CopyableField,
    url: string,
    submitUrl?: string,
  ): Promise<boolean> {
    const pairings = await this.store.load();
    try {
      const reply = await this.sendEncrypted("keefast-copy-field", {
        uuid,
        field,
        url,
        submitUrl: submitUrl ?? url,
        keys: pairings.map(({ id, key }) => ({ id, key })),
      });
      return reply.copied === true;
    } catch (error) {
      if (error instanceof KeefastError && error.code === NO_LOGINS_FOUND) return false;
      throw error;
    }
  }

  /**
   * Asks keefast to copy a field of the Entry `uuid`, found by {@link searchWithoutSite}, naming
   * no site: keefast copies from any Entry a search could find, remembers nothing for a site, and
   * sends the value neither here nor to a page. Says whether it copied.
   */
  async copyFieldWithoutSite(uuid: string, field: CopyableField): Promise<boolean> {
    const pairings = await this.store.load();
    try {
      const reply = await this.sendEncrypted("keefast-copy-field", {
        uuid,
        field,
        keys: pairings.map(({ id, key }) => ({ id, key })),
      });
      return reply.copied === true;
    } catch (error) {
      if (error instanceof KeefastError && error.code === NO_LOGINS_FOUND) return false;
      throw error;
    }
  }

  /**
   * Asks keefast to copy `password`, one its generator made on this connection, so that keefast
   * clears it from the clipboard after its wait and keeps it out of clipboard history
   * (`keefast-copy-generated`). keefast copies nothing it didn't generate here, and takes the
   * request only from an extension that proved a Pairing, which this proves first. Says whether
   * it copied.
   */
  async copyGenerated(password: string): Promise<boolean> {
    if (!(await this.provenPairing())) {
      throw new KeefastError("failed", "The extension isn't paired with an open Vault");
    }
    try {
      const reply = await this.sendEncrypted("keefast-copy-generated", { password });
      return reply.copied === true;
    } catch (error) {
      if (error instanceof KeefastError && error.code === NO_LOGINS_FOUND) return false;
      throw error;
    }
  }

  /**
   * A new password, made with the user's generator settings in keefast. Fails as denied when
   * the settings can't make one.
   */
  async generatePassword(): Promise<string> {
    const reply = await this.sendEncrypted("generate-password", {});
    // KeePassXC answered in an Entry, before it answered with the password alone.
    const [entry] = Array.isArray(reply.entries) ? (reply.entries as Message[]) : [];
    const password = reply.password ?? entry?.password;
    if (typeof password !== "string" || password === "") throw unanswered();
    return password;
  }

  /**
   * A new password from keefast's generator with the user's settings, but for a `length` or
   * whether it has `symbols`, as the palette's generator asks for one password: keefast's own
   * protocol extension (`keefast-generate-password`), which changes none of the settings. Fails
   * as denied when keefast can't make such a password.
   */
  async generatePasswordWith(overrides: GeneratorOverrides): Promise<string> {
    const reply = await this.sendEncrypted("keefast-generate-password", { ...overrides });
    const password = reply.password;
    if (typeof password !== "string" || password === "") throw unanswered();
    return password;
  }

  /**
   * Asks keefast to lock every Vault, when the user clicks Lock Vaults: never on the extension's
   * own. keefast takes it only from an extension that proved a Pairing with an open Vault on
   * this connection (`lock-database`, ADR 0003), so this proves one first. keefast may save or
   * ask the user about unsaved changes before it locks; the `locked` event says when it has.
   */
  async lockVaults(): Promise<void> {
    if (!(await this.provenPairing())) {
      throw new KeefastError("failed", "The extension isn't paired with an open Vault");
    }
    await this.sendEncrypted("lock-database", {});
  }

  /**
   * Asks keefast to bring its window to the front, from the Tray if it is hidden there, when
   * the user clicks Open keefast, so they can unlock it there: never on the extension's own.
   * keefast's own protocol extension (`keefast-focus-app`, ADR 0003), answered while every Vault
   * is locked. It doesn't start keefast, which is the user's to do (ADR 0001).
   */
  async focusApp(): Promise<void> {
    await this.sendEncrypted("keefast-focus-app", {});
  }

  /**
   * Fails unless keefast is running with a Vault open. Gives the hash of the Vault keefast deals
   * with the browser in, if keefast says it.
   */
  private async checkUnlocked(): Promise<string | undefined> {
    const pairings = await this.store.load();
    const reply = await this.sendEncrypted("get-databasehash", {
      connectedKeys: pairings.map(({ id }) => id),
    });
    return typeof reply.hash === "string" && reply.hash !== "" ? reply.hash : undefined;
  }

  /** The first stored Pairing keefast knows, proven on this connection. */
  private async provenPairing(): Promise<Pairing | undefined> {
    for (const pairing of await this.store.load()) {
      if (await this.isPaired(pairing)) return pairing;
    }
    return undefined;
  }

  private async isPaired(pairing: Pairing): Promise<boolean> {
    return (await this.pairedVault(pairing)) !== undefined;
  }

  /**
   * The hash of the open Vault keefast knows `pairing` in, proven on this connection, or none
   * when no open Vault knows it; empty when keefast doesn't say which Vault.
   */
  private async pairedVault(pairing: Pairing): Promise<string | undefined> {
    try {
      const reply = await this.sendEncrypted("test-associate", {
        id: pairing.id,
        key: pairing.key,
      });
      return typeof reply.hash === "string" ? reply.hash : "";
    } catch (error) {
      if (error instanceof KeefastError && error.reason === "failed") return undefined;
      throw error;
    }
  }

  /** Sends an encrypted request, and opens its reply. */
  private async sendEncrypted(
    action: string,
    fields: Message,
    { waitsForUser = false } = {},
  ): Promise<Message> {
    const session = await this.keyExchange();
    const nonce = randomNonce();
    const sealed = nacl.box(
      new TextEncoder().encode(JSON.stringify({ action, ...fields })),
      nonce,
      session.hostKey!,
      session.keys.secretKey,
    );
    const reply = await this.request(
      session,
      { action, message: encodeBase64(sealed), nonce: encodeBase64(nonce) },
      waitsForUser,
    );
    const expected = encodeBase64(incrementNonce(nonce));
    if (reply.nonce !== expected || typeof reply.message !== "string") {
      throw unanswered();
    }
    const opened = nacl.box.open(
      decodeBase64(reply.message),
      decodeBase64(expected),
      session.hostKey!,
      session.keys.secretKey,
    );
    if (!opened) {
      throw new KeefastError("failed", "keefast's reply can't be opened");
    }
    const message = parseMessage(opened);
    if (message?.nonce !== expected) {
      throw unanswered();
    }
    return message;
  }

  /** The current session, connecting and exchanging keys first if there is none. */
  private keyExchange(): Promise<Session> {
    if (!this.ready) {
      const session = this.open();
      const nonce = randomNonce();
      this.ready = this.request(session, {
        action: "change-public-keys",
        publicKey: encodeBase64(session.keys.publicKey),
        nonce: encodeBase64(nonce),
      }).then((reply) => {
        if (
          reply.nonce !== encodeBase64(incrementNonce(nonce)) ||
          typeof reply.publicKey !== "string"
        ) {
          throw new KeefastError("failed", "keefast's key exchange failed");
        }
        session.hostKey = decodeBase64(reply.publicKey);
        return session;
      });
      // A failed exchange leaves no session behind: the next request starts over.
      this.ready.catch(() => {
        if (this.session === session) this.close(session);
      });
    }
    return this.ready;
  }

  private open(): Session {
    const session: Session = {
      port: this.connect(),
      keys: nacl.box.keyPair(),
      pending: new Map(),
    };
    this.session = session;
    session.port.onMessage((reply) => this.receive(session, reply as Message));
    session.port.onDisconnect(() => this.close(session));
    return session;
  }

  /**
   * Ends a session, failing its requests still waiting, so the next request reconnects. Ending
   * the current one tells the listeners: keefast can't tell this extension anything more until
   * it reconnects.
   */
  private close(session: Session, error?: KeefastError): void {
    const current = this.session === session;
    if (current) {
      this.session = undefined;
      this.ready = undefined;
      session.port.disconnect();
    }
    const pending = [...session.pending.values()];
    session.pending.clear();
    const reason = error ?? notRunning();
    pending.forEach(({ reject }) => reject(reason));
    if (current) this.emit({ type: "disconnected" });
  }

  private emit(event: KeefastEvent): void {
    for (const listener of [...this.listeners]) {
      try {
        listener(event);
      } catch {
        // One listener failing doesn't keep the event from the others.
      }
    }
  }

  private request(session: Session, message: Message, waitsForUser = false): Promise<Message> {
    const requestID = String(this.nextRequest++);
    return new Promise((resolve, reject) => {
      const timer = waitsForUser
        ? undefined
        : setTimeout(() => {
            this.close(session, new KeefastError("not-running", "keefast didn't answer"));
          }, ANSWER_TIMEOUT_MS);
      session.pending.set(requestID, {
        resolve: (reply) => {
          clearTimeout(timer);
          resolve(reply);
        },
        reject: (error) => {
          clearTimeout(timer);
          reject(error);
        },
      });
      session.port.postMessage({ ...message, clientID: this.clientId, requestID });
    });
  }

  private receive(session: Session, reply: Message): void {
    if (reply.requestID === undefined) {
      // keefast's news, which answers no request. Only the current session's: an old one's
      // port may still deliver what was on its way.
      const event = BROADCASTS.get(reply.action);
      if (event && this.session === session) this.emit(event);
      return;
    }
    const requestID = String(reply.requestID);
    const pending = session.pending.get(requestID);
    if (!pending) return;
    session.pending.delete(requestID);
    if (reply.errorCode === undefined) {
      pending.resolve(reply);
    } else {
      pending.reject(protocolError(String(reply.errorCode)));
    }
  }
}

/** A decrypted message, or none if it isn't a JSON object. */
function parseMessage(bytes: Uint8Array): Message | undefined {
  try {
    const message: unknown = JSON.parse(new TextDecoder().decode(bytes));
    return typeof message === "object" && message !== null ? (message as Message) : undefined;
  } catch {
    return undefined;
  }
}

/** The status an error means, for the reasons that stand in the way; others are thrown again. */
function statusOf(error: unknown): Exclude<Status, "paired" | "unpaired"> {
  if (error instanceof KeefastError && error.reason !== "failed" && error.reason !== "denied") {
    return error.reason;
  }
  throw error;
}

function protocolError(code: string): KeefastError {
  switch (code) {
    case DATABASE_NOT_OPENED:
      return new KeefastError("locked", "keefast is locked", code);
    case NOT_RUNNING:
      return new KeefastError("not-running", "keefast is not running", code);
    case ACTION_CANCELLED_OR_DENIED:
      return new KeefastError("denied", "Turned down in keefast", code);
    default:
      return new KeefastError("failed", `keefast answered with error ${code}`, code);
  }
}

function toEntry(entry: Record<string, unknown>): Entry {
  return {
    uuid: String(entry.uuid ?? ""),
    name: String(entry.name ?? ""),
    username: String(entry.login ?? ""),
    password: String(entry.password ?? ""),
    hasTotp: typeof entry.totp === "string" && entry.totp !== "",
    group: String(entry.group ?? ""),
  };
}

function toFoundEntry(entry: Record<string, unknown>): FoundEntry {
  return {
    uuid: String(entry.uuid ?? ""),
    name: String(entry.name ?? ""),
    username: String(entry.login ?? ""),
    url: String(entry.url ?? ""),
    group: String(entry.group ?? ""),
    vault: String(entry.vault ?? ""),
    hasTotp: entry.hasTotp === true,
  };
}
