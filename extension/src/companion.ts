// What the popup, the command palette, the icons in sign-in fields and the shortcut do: ask
// keefast for the page's Entries, and fill the one the user picks, with its TOTP code on a 2FA
// step; search the paired Vaults for one when none is for the site, and fill the one picked; or
// fill a password keefast's generator made. Entries' passwords and TOTP codes stay here, never
// in the popup or the palette, for two minutes at most, so that a sign-in's next steps fill the
// Entry its first step did; they show only a generated password, for the user to see what they
// sign up with. Then, what the page does: offer keefast the logins the user submits there that
// it doesn't have yet, with the username a first step submitted alone, kept here in memory for
// a few minutes, when the password's step has none. On a payment form, list the Entries with a
// Card and fill the one the user picks (ADR 0010), whose values likewise stay here until filled.
// A site with several Entries may have a Main Entry, remembered here by UUID alone, which the
// icons and the shortcut fill without asking; never a Card. For the context menu and the popup,
// keefast copies an Entry's field, or a password its generator made, to the clipboard itself, so
// copying brings no value here; when the user lets it, keefast copies an Entry's TOTP code so
// right after its login is filled, for the site's 2FA step to come. The popup also searches, and
// makes passwords, on a tab with no site to fill.
import nacl from "tweetnacl";
import type { SubmittedLogin } from "./capture";
import { encodeBase64 } from "./crypto";
import { type Credentials, type PageFields, isPaymentShortcut, isTwoFactorStep } from "./forms";
import {
  KeefastError,
  type CopyableField,
  type Entry,
  type FoundEntry,
  type GeneratorOverrides,
  type KeefastClient,
} from "./keefast";
import { type CardValues, type PaymentToken, valuesFor } from "./payment";
import type { FillPart } from "./target-fill";

/** A page the extension may fill, as its login form sees it. */
export interface Page {
  url: string;
  origin: string;
  /** Where the page's login form submits to. */
  submitUrl?: string;
}

/** A page as the extension finds it when the user asks to fill it. */
export interface InspectedPage extends Page {
  /** What the page has to fill. */
  fields: PageFields;
}

/** A document in a tab, the page or one of its frames, with payment fields. */
export interface PaymentFrame {
  /** The browser's id of the document: filling it fails once it has navigated. */
  documentId: string;
  frameId: number;
  url: string;
  origin: string;
  /** What its payment fields take. */
  tokens: PaymentToken[];
}

/** A frame the user clicked keefast's icon in, whose origin may get a Card's values. */
export interface ChosenFrame {
  url: string;
  origin: string;
}

/** The browser's tabs, as far as filling them goes. */
export interface Tabs {
  /** The page in a tab, or none if the extension can't fill it. */
  inspect(tab: number): Promise<InspectedPage | undefined>;
  /**
   * Fills an Entry into the tab's login form, and its TOTP code into a 2FA field, if the tab is
   * still at `origin`.
   */
  fill(tab: number, origin: string, credentials: Credentials): Promise<boolean>;
  /** Fills a new password into the tab's new password fields, if the tab is still at `origin`. */
  fillNewPassword(tab: number, origin: string, password: string): Promise<boolean>;
  /**
   * Fills one value, a username, password or TOTP code, into the input the user right-clicked,
   * or else the page's field for it, if the tab is still at `origin`.
   */
  fillPart(
    tab: number,
    origin: string,
    part: Exclude<FillPart, "login">,
    value: string,
  ): Promise<boolean>;
  /**
   * Fills a generated password into the tab's new password fields, or else the input the user
   * right-clicked, if the tab is still at `origin`.
   */
  fillNewPasswordTargeted(tab: number, origin: string, password: string): Promise<boolean>;
  /** The documents in the tab with payment fields the extension may read: the page, and frames. */
  paymentFrames(tab: number): Promise<PaymentFrame[]>;
  /** Fills a Card's values into a document's payment fields, if it is still at its origin. */
  fillPayment(tab: number, frame: PaymentFrame, values: CardValues): Promise<boolean>;
}

/**
 * Where the extension remembers each site's Main Entry, by the site's origin and the Entry's
 * UUID alone, and whether the user lets it remember the first Entry picked (ADR 0007).
 */
export interface SiteDefaultsStore {
  get(origin: string): Promise<string | undefined>;
  set(origin: string, uuid: string): Promise<void>;
  clear(origin: string): Promise<void>;
  autoSetOnPick(): Promise<boolean>;
}

const NO_DEFAULTS: SiteDefaultsStore = {
  get: async () => undefined,
  set: async () => {},
  clear: async () => {},
  autoSetOnPick: async () => false,
};

/** What the user chose for the extension, which the Companion reads when it needs it. */
export interface CompanionSettings {
  /**
   * Whether, right after filling a login on a page with no 2FA field yet, keefast copies the
   * Entry's TOTP code, for the site's 2FA step to come.
   */
  copyTotpOnFill(): Promise<boolean>;
}

const NO_SETTINGS: CompanionSettings = { copyTotpOnFill: async () => false };

/** An Entry as the popup and the palette list it, without its password. */
export interface EntrySummary {
  uuid: string;
  name: string;
  username: string;
  hasTotp: boolean;
  /** The name of the Group the Entry is in. */
  group: string;
}

/** The Entries that can fill a page, and what the page has to fill. */
export interface PageEntries {
  entries: EntrySummary[];
  fields: PageFields;
  /** The UUID of the site's remembered Main Entry, when set and present in `entries`. */
  mainEntry?: string;
}

/** How long the Entries keefast gave for a tab are kept for the user to pick one. */
const KEEP_ENTRIES_MS = 2 * 60_000;

/** How long a password keefast's generator made for a tab is kept for the user to fill it. */
const KEEP_GENERATED_MS = 2 * 60_000;

/**
 * How long the extension remembers which Entries a tab's site has, to tell a login submitted
 * there from one keefast already has.
 */
const KNOW_ENTRIES_MS = 15 * 60_000;

/**
 * How long the Entry filled in a tab is filled again, rather than the site's Main Entry, on the
 * sign-in's next steps: its password step, then its 2FA step.
 */
const FILLED_STEPS_MS = 5 * 60_000;

/**
 * How long the username a sign-in's first step submitted alone is kept, in memory only, for its
 * password step.
 */
const KEEP_USERNAME_STEP_MS = 5 * 60_000;

/** Kept for a tab until its expiry. */
interface Kept {
  expiry: ReturnType<typeof setTimeout>;
}

interface Listed extends Kept {
  origin: string;
  /** The page and form the Entries were given for, which copying names to keefast again. */
  url: string;
  submitUrl?: string;
  entries: Entry[];
  /** What the page had to fill when last looked at. */
  fields: PageFields;
}

/** A password keefast's generator made for the page at `origin`, until filled there. */
interface Generated extends Kept {
  origin: string;
  password: string;
}

/** An Entry the extension listed for a site, without its password. */
interface KnownEntry {
  uuid: string;
  username: string;
  /** The Entry's username and password, as {@link Companion.fingerprint} hashes them. */
  loginHash: string;
  /** Its password alone, hashed likewise, to match the password a password change replaces. */
  passwordHash: string;
}

/** What the extension knows of a site in a tab, to make sense of logins submitted there. */
interface Known {
  origin: string;
  entries: KnownEntry[];
  /** The Entry last filled in the tab, and when. */
  filled?: string;
  filledAt?: number;
  /** The logins already offered to keefast from the tab, hashed. */
  offered: Set<string>;
  expiry?: ReturnType<typeof setTimeout>;
}

/** The username a sign-in's first step submitted alone, until its password step. */
interface UsernameStep extends Kept {
  username: string;
}

/** The key of what is kept for a site in a tab: the page's and its frames' sites each have one. */
const siteKey = (tab: number, origin: string) => `${tab} ${origin}`;

export class Companion {
  private listed = new Map<number, Listed>();
  /** By {@link siteKey}. */
  private known = new Map<string, Known>();
  private generated = new Map<number, Generated>();
  /** By {@link siteKey}. */
  private usernameSteps = new Map<string, UsernameStep>();
  /** Salts the hashes kept of passwords, so they can't be looked up. */
  private readonly salt = nacl.randomBytes(32);

  constructor(
    private readonly client: KeefastClient,
    private readonly tabs: Tabs,
    private readonly defaults: SiteDefaultsStore = NO_DEFAULTS,
    private readonly settings: CompanionSettings = NO_SETTINGS,
  ) {}

  /**
   * The Entries that can fill the page in `tab`, or none if the extension can't fill the page.
   * On a 2FA step (or with `filter: "totp"`), those are the Entries with TOTP; with
   * `filter: "all"`, all matching Entries are returned. When a Main Entry is saved for the site
   * and present among the returned Entries, it is sorted first and named in `mainEntry`. With
   * `refresh`, keefast is asked again rather than the Entries it gave a moment ago reused.
   */
  async entries(
    tab: number,
    options?: { filter?: "totp" | "all"; refresh?: boolean },
  ): Promise<PageEntries | undefined> {
    if (options?.refresh) this.forget(tab);
    const listed = await this.listFor(tab);
    if (!listed) return undefined;
    const filling =
      options?.filter === "totp"
        ? listed.entries.filter((entry) => entry.hasTotp)
        : options?.filter === "all"
          ? listed.entries
          : entriesFilling(listed);
    const savedMain = await this.defaults.get(listed.origin);
    const mainEntry =
      savedMain !== undefined && filling.some((entry) => entry.uuid === savedMain)
        ? savedMain
        : undefined;
    const ordered = sortMainFirst(filling, mainEntry);
    return {
      entries: ordered.map(({ uuid, name, username, hasTotp, group }) => ({
        uuid,
        name,
        username,
        hasTotp,
        group,
      })),
      fields: listed.fields,
      ...(mainEntry ? { mainEntry } : {}),
    };
  }

  /**
   * Pins the Entry `uuid` as the Main Entry of the site in `tab`, or of `origin`, or unpins the
   * site's with `null`: the user's choice, whether or not the extension remembers picks.
   */
  async setMainEntry(tab: number, uuid: string | null, origin?: string): Promise<void> {
    const siteOrigin =
      origin ?? this.listed.get(tab)?.origin ?? (await this.tabs.inspect(tab))?.origin;
    if (!siteOrigin) return;
    if (uuid === null) await this.defaults.clear(siteOrigin);
    else await this.defaults.set(siteOrigin, uuid);
  }

  /**
   * Fills the listed Entry `uuid` into `tab`, with its current TOTP code if the page has a 2FA
   * field, or only its `part`, and says whether it did. Picked by the user, rather than filled
   * by the shortcut, it may become the site's Main Entry.
   */
  async fill(
    tab: number,
    uuid: string,
    options?: { part?: FillPart; fromShortcut?: boolean },
  ): Promise<boolean> {
    const part = options?.part ?? "login";
    const listed = this.listed.get(tab);
    const entry = listed?.entries.find((entry) => entry.uuid === uuid);
    if (!listed || !entry) return false;
    const { origin, fields, entries } = listed;
    const matching =
      part === "totp"
        ? entries.filter((item) => item.hasTotp)
        : part === "username" || part === "password"
          ? entries
          : entriesFilling(listed);
    // Kept until it expires, not dropped once filled: the sign-in's next step, such as its
    // password or 2FA step, fills the same Entry.
    let filled = false;
    if (part === "login") {
      const credentials: Credentials = { username: entry.username, password: entry.password };
      if (fields.totp && entry.hasTotp) {
        // Asked now, not taken from the listing: the code changes every 30 seconds or so.
        credentials.totp = await this.client.totp(entry.uuid);
        // keefast gives it only while the Entry is the site's: listing it again may tell.
        if (credentials.totp === undefined && isTwoFactorStep(fields)) {
          this.forget(tab);
          return false;
        }
      }
      filled = await this.tabs.fill(tab, origin, credentials);
      if (filled && entry.hasTotp && !fields.totp) {
        await this.copyTotpForNextStep(entry.uuid, listed.url, listed.submitUrl);
      }
    } else if (part === "username") {
      filled = await this.tabs.fillPart(tab, origin, "username", entry.username);
    } else if (part === "password") {
      filled = await this.tabs.fillPart(tab, origin, "password", entry.password);
    } else {
      if (!entry.hasTotp) return false;
      const totp = await this.client.totp(entry.uuid);
      if (totp === undefined) return false;
      filled = await this.tabs.fillPart(tab, origin, "totp", totp);
    }
    const known = this.known.get(siteKey(tab, origin));
    if (filled && known) this.noteFilled(known, entry.uuid);
    if (filled && !options?.fromShortcut) {
      await this.maybeAutoSetMain(origin, matching, entry.uuid);
    }
    return filled;
  }

  /**
   * The Entries in the paired Vaults matching `query`, for the user to pick one for the page in
   * `tab` in the command palette; none if the extension can't fill the page.
   */
  async search(tab: number, query: string): Promise<FoundEntry[] | undefined> {
    const page = await this.tabs.inspect(tab);
    if (!page) return undefined;
    if (query.trim() === "") return [];
    return this.client.search(page.url, page.submitUrl, query);
  }

  /**
   * Fills the Entry `uuid` the user picked in the command palette, found by {@link search},
   * into `tab`, with its TOTP code if the page has a 2FA field (or only `options.part`), and
   * says whether it did. keefast remembers the pick for the site, and with `addUrl` adds the
   * site to the Entry.
   */
  async fillPicked(
    tab: number,
    uuid: string,
    addUrl: boolean,
    options?: { part?: FillPart },
  ): Promise<boolean> {
    const part = options?.part ?? "login";
    const page = await this.tabs.inspect(tab);
    if (!page) return false;
    const entry = await this.client.pick(uuid, page.url, page.submitUrl, addUrl);
    if (!entry) return false;
    const before = this.listed.get(tab);
    // The site's Entries listed a moment ago may no longer be all it has.
    this.forget(tab);
    const { origin, fields } = page;
    let filled = false;
    if (part === "login") {
      const credentials: Credentials = { username: entry.username, password: entry.password };
      // The code came with the Entry, a moment ago.
      if (fields.totp && entry.totp !== undefined) credentials.totp = entry.totp;
      if (isTwoFactorStep(fields) && credentials.totp === undefined) return false;
      filled = await this.tabs.fill(tab, origin, credentials);
      if (filled && entry.totp !== undefined && !fields.totp) {
        await this.copyTotpForNextStep(entry.uuid, page.url, page.submitUrl);
      }
    } else if (part === "username") {
      filled = await this.tabs.fillPart(tab, origin, "username", entry.username);
    } else if (part === "password") {
      filled = await this.tabs.fillPart(tab, origin, "password", entry.password);
    } else {
      if (entry.totp === undefined) return false;
      filled = await this.tabs.fillPart(tab, origin, "totp", entry.totp);
    }
    const known = this.knownAt(tab, origin);
    if (!known.entries.some((other) => other.uuid === entry.uuid)) {
      known.entries.push(this.knownEntry(entry));
    }
    if (filled) this.noteFilled(known, entry.uuid);
    // Only once the site is added to the Entry: keefast lists it for the site from then on, so
    // it can be the site's Main Entry.
    if (filled && addUrl && before?.origin === origin) {
      const others = entriesFilling(before).filter((other) => other.uuid !== entry.uuid);
      await this.maybeAutoSetMain(origin, [...others, entry], entry.uuid);
    }
    return filled;
  }

  /**
   * The Entries with a Card in the paired Vaults matching `query`, all of them for an empty one,
   * for the user to pick one in the command palette over the page in `tab`; none if the
   * extension can't fill the page.
   */
  async cards(tab: number, query: string): Promise<FoundEntry[] | undefined> {
    const page = await this.tabs.inspect(tab);
    if (!page) return undefined;
    return this.client.searchForm("payment", page.url, page.submitUrl, query);
  }

  /**
   * Fills the Card of the Entry `uuid`, which the user picked in the command palette, into the
   * payment fields in `tab`: the page's own, and those of frames from the page's origin or from
   * `frame`'s, the one the user clicked keefast's icon in. A frame from any other origin gets
   * nothing, and each gets only the values its fields take. keefast is asked only when there is
   * a field to fill; it remembers the pick for the site and the frame. Says whether it filled any.
   */
  async fillCard(tab: number, uuid: string, frame?: ChosenFrame): Promise<boolean> {
    const page = await this.tabs.inspect(tab);
    if (!page) return false;
    const origins = new Set([page.origin, frame?.origin ?? page.origin]);
    const targets = (await this.tabs.paymentFrames(tab)).filter(
      (target) => origins.has(target.origin) && target.tokens.length > 0,
    );
    if (targets.length === 0) return false;
    const card = await this.client.fillForm(
      "payment",
      uuid,
      page.url,
      page.submitUrl,
      frame?.url ?? page.url,
    );
    if (!card) return false;
    let filled = false;
    for (const target of targets) {
      const values = valuesFor(target.tokens, card.values);
      if (Object.keys(values).length === 0) continue;
      if (await this.tabs.fillPayment(tab, target, values)) filled = true;
    }
    return filled;
  }

  /**
   * A new password from keefast's generator, for the page in `tab`, or none if the extension
   * can't fill the page. It is kept for a while for {@link fillGenerated} to fill. With
   * `overrides`, its length or symbols differ from the user's settings for this password.
   */
  async generate(tab: number, overrides?: GeneratorOverrides): Promise<string | undefined> {
    const page = await this.tabs.inspect(tab);
    if (!page) return undefined;
    const password =
      overrides && (overrides.length !== undefined || overrides.symbols !== undefined)
        ? await this.client.generatePasswordWith(overrides)
        : await this.client.generatePassword();
    drop(this.generated, tab);
    this.generated.set(tab, {
      origin: page.origin,
      password,
      expiry: setTimeout(() => drop(this.generated, tab), KEEP_GENERATED_MS),
    });
    return password;
  }

  /**
   * Fills the password last generated for `tab` into its new password fields, if the tab is
   * still at the site it was made for, and says whether it did.
   */
  async fillGenerated(tab: number): Promise<boolean> {
    const generated = this.generated.get(tab);
    if (!generated) return false;
    drop(this.generated, tab);
    return this.tabs.fillNewPassword(tab, generated.origin, generated.password);
  }

  /**
   * Fills a new password from keefast's generator into the page's new password fields, or else
   * the input the user right-clicked, for the context menu; says whether it did.
   */
  async generateAndFill(tab: number): Promise<boolean> {
    const page = await this.tabs.inspect(tab);
    if (!page) return false;
    const password = await this.client.generatePassword();
    return this.tabs.fillNewPasswordTargeted(tab, page.origin, password);
  }

  /**
   * Fills the page's only Entry, or its Main Entry when keefast gives it for the site now; or
   * only one `part` of it. A payment form gets nothing: a Card is never filled unpicked
   * (ADR 0010). With several Entries and no Main Entry among them, none, or keefast
   * unavailable, the user should see the palette or the popup to choose, or to learn what's
   * wrong.
   */
  async shortcut(tab: number, part: FillPart = "login"): Promise<"filled" | "choose"> {
    try {
      const listed = await this.listFor(tab);
      if (!listed) return "choose";
      if (part === "login" && isPaymentShortcut(listed.fields)) return "choose";
      const entries =
        part === "totp"
          ? listed.entries.filter((entry) => entry.hasTotp)
          : part === "username" || part === "password"
            ? listed.entries
            : entriesFilling(listed);
      const target = await this.pickSingleOrMain(tab, listed.origin, entries);
      if (target && (await this.fill(tab, target.uuid, { part, fromShortcut: true }))) {
        return "filled";
      }
    } catch (error) {
      if (!(error instanceof KeefastError)) throw error;
    }
    return "choose";
  }

  /**
   * Has keefast copy a `field` of the page's only Entry, or of its Main Entry, to the clipboard
   * itself, as the shortcut picks one to fill. With several Entries and no Main Entry among
   * them, or none, the user should choose in the palette. `"nothing"` when the field is empty,
   * or keefast no longer gives the Entry to the site.
   */
  async copy(tab: number, field: CopyableField): Promise<"copied" | "choose" | "nothing"> {
    const listed = await this.listFor(tab);
    if (!listed) return "choose";
    const entries =
      field === "totp" ? listed.entries.filter((entry) => entry.hasTotp) : listed.entries;
    const target = await this.pickSingleOrMain(tab, listed.origin, entries);
    if (!target) return "choose";
    const copied = await this.client.copyField(target.uuid, field, listed.url, listed.submitUrl);
    if (!copied) {
      // The site's Entries listed a moment ago may no longer be all it has.
      this.forget(tab);
      return "nothing";
    }
    return "copied";
  }

  /**
   * Has keefast copy a `field` of the listed Entry `uuid` the user picked in the command
   * palette; says whether it did. It may become the site's Main Entry, as a fill would.
   */
  async copyListed(tab: number, uuid: string, field: CopyableField): Promise<boolean> {
    const listed = this.listed.get(tab);
    const entry = listed?.entries.find((item) => item.uuid === uuid);
    if (!listed || !entry) return false;
    const matching =
      field === "totp" ? listed.entries.filter((item) => item.hasTotp) : listed.entries;
    const { origin, url, submitUrl } = listed;
    this.forget(tab);
    const copied = await this.client.copyField(entry.uuid, field, url, submitUrl);
    if (copied) await this.maybeAutoSetMain(origin, matching, entry.uuid);
    return copied;
  }

  /**
   * Has keefast copy a `field` of the Entry `uuid` the user picked in the command palette,
   * found by {@link search}; says whether it did. Picking it gives it to the site first, as
   * filling it would: keefast remembers the pick, and with `addUrl` adds the site to the Entry.
   */
  async copyPicked(
    tab: number,
    uuid: string,
    field: CopyableField,
    addUrl: boolean,
  ): Promise<boolean> {
    const page = await this.tabs.inspect(tab);
    if (!page) return false;
    const entry = await this.client.pick(uuid, page.url, page.submitUrl, addUrl);
    if (!entry) return false;
    this.forget(tab);
    return this.client.copyField(entry.uuid, field, page.url, page.submitUrl);
  }

  /**
   * Has keefast copy a `field` of the Entry `uuid` listed for the site in `tab`, for the popup's
   * quick-copy buttons; says whether it did. Unlike {@link copyListed}, the site's Entries stay
   * listed, so the user can copy another field of it next. It may become the site's Main Entry,
   * as a fill would.
   */
  async copyForSite(tab: number, uuid: string, field: CopyableField): Promise<boolean> {
    const listed = await this.listFor(tab);
    const entry = listed?.entries.find((item) => item.uuid === uuid);
    if (!listed || !entry) return false;
    const matching =
      field === "totp" ? listed.entries.filter((item) => item.hasTotp) : listed.entries;
    const copied = await this.client.copyField(uuid, field, listed.url, listed.submitUrl);
    if (!copied) {
      // keefast may no longer give the Entry to the site.
      this.forget(tab);
      return false;
    }
    await this.maybeAutoSetMain(listed.origin, matching, uuid);
    return true;
  }

  /**
   * The Entries in the paired Vaults matching `query`, for the popup: for the page in `tab`, as
   * {@link search} finds them, or, on a tab with no site to fill, such as a new tab page or a
   * PDF, naming no site. Never their passwords, and nothing for an empty query.
   */
  async find(tab: number, query: string): Promise<FoundEntry[]> {
    if (query.trim() === "") return [];
    const page = await this.tabs.inspect(tab);
    return page
      ? this.client.search(page.url, page.submitUrl, query)
      : this.client.searchWithoutSite(query);
  }

  /**
   * Has keefast copy a `field` of the Entry `uuid` that {@link find} found, naming no site:
   * keefast remembers nothing for one, and the value comes neither here nor to a page. Says
   * whether it copied.
   */
  copyFound(uuid: string, field: CopyableField): Promise<boolean> {
    return this.client.copyFieldWithoutSite(uuid, field);
  }

  /**
   * A new password from keefast's generator, for the popup on any tab: kept for
   * {@link fillGenerated} when the extension can fill the page in `tab`, as {@link generate}
   * keeps it, and otherwise only shown, for the user to copy.
   */
  async generateAnywhere(tab: number): Promise<string> {
    return (await this.generate(tab)) ?? (await this.client.generatePassword());
  }

  /**
   * Has keefast copy `password`, one its generator just made for the extension, so that keefast
   * clears it after its wait and keeps it out of clipboard history; says whether it did.
   */
  copyGenerated(password: string): Promise<boolean> {
    return this.client.copyGenerated(password);
  }

  /**
   * After a login was filled on a page with no 2FA field yet, has keefast copy the Entry's
   * current TOTP code, when the user lets it, so the code is ready for the site's 2FA step and
   * keefast clears it after its wait. Copying is a convenience: it failing leaves the fill as it
   * was.
   */
  private async copyTotpForNextStep(
    uuid: string,
    url: string,
    submitUrl: string | undefined,
  ): Promise<void> {
    try {
      if (!(await this.settings.copyTotpOnFill())) return;
      await this.client.copyField(uuid, "totp", url, submitUrl);
    } catch {
      // keefast copied nothing; the login is filled all the same.
    }
  }

  /**
   * Keeps the username a sign-in's first step submitted alone on the site at `origin` in `tab`,
   * in memory for a few minutes, for its password step. keefast is told nothing.
   */
  usernameStep(tab: number, origin: string, username: string): void {
    const key = siteKey(tab, origin);
    drop(this.usernameSteps, key);
    this.usernameSteps.set(key, {
      username,
      expiry: setTimeout(() => drop(this.usernameSteps, key), KEEP_USERNAME_STEP_MS),
    });
  }

  /**
   * Forgets what was kept for `tab`'s sites other than `origin`, the site it went to: the
   * usernames of first steps, the Entries it knew, the one it filled. With no `origin`, the tab
   * was closed, and everything is forgotten.
   */
  navigated(tab: number, origin?: string): void {
    const prefix = `${tab} `;
    const stays = origin === undefined ? undefined : siteKey(tab, origin);
    for (const key of [...this.usernameSteps.keys()]) {
      if (key.startsWith(prefix) && key !== stays) drop(this.usernameSteps, key);
    }
    for (const [key, known] of [...this.known]) {
      if (key.startsWith(prefix) && key !== stays) {
        clearTimeout(known.expiry);
        this.known.delete(key);
      }
    }
    if (origin === undefined || this.listed.get(tab)?.origin !== origin) this.forget(tab);
  }

  /**
   * Offers keefast a login the user submitted on `page`, in `tab`, for the user to save there,
   * unless it is an Entry keefast listed for the site, or was offered already. A login without
   * a username, as a sign-in's password step submits, takes the one its first step submitted.
   * It updates the Entry it changes the password of, when the extension knows which. Waits for
   * the user. Nothing is asked of keefast but to save: not the site's Entries.
   */
  async submitted(tab: number, page: Page, submitted: SubmittedLogin): Promise<void> {
    const step = this.usernameSteps.get(siteKey(tab, page.origin));
    const login =
      submitted.username === "" && step ? { ...submitted, username: step.username } : submitted;
    const known = this.knownAt(tab, page.origin);
    const fingerprint = this.fingerprint(login.username, login.password);
    if (known.offered.has(fingerprint) || this.isListed(known, login)) return;
    const updates = this.updatedEntry(known, login);
    known.offered.add(fingerprint);
    try {
      const saved = await this.client.saveLogin({
        url: page.url,
        submitUrl: page.submitUrl,
        username: login.username || (updates?.username ?? ""),
        password: login.password,
        uuid: updates?.uuid,
      });
      // The site's Entries listed a moment ago no longer are all it has.
      if (saved) this.forget(tab);
    } catch (error) {
      // Not offered after all: it may be once keefast is unlocked.
      known.offered.delete(fingerprint);
      throw error;
    }
  }

  /** Whether a sign-in is with an Entry listed for the site, as it is. */
  private isListed(known: Known, { username, password, current }: SubmittedLogin): boolean {
    if (current !== undefined) return false;
    const login = this.fingerprint(username, password);
    const alone = this.fingerprint("", password);
    return known.entries.some(
      (entry) => entry.loginHash === login || (username === "" && entry.passwordHash === alone),
    );
  }

  /**
   * The listed Entry a login updates: the one whose password a password change replaces, or
   * else the one with its username. Without a username, the one just filled, or else the
   * site's only Entry on a password change.
   */
  private updatedEntry(known: Known, { username, current }: SubmittedLogin) {
    const { entries, filled } = known;
    if (current !== undefined) {
      const replaced = this.fingerprint("", current);
      const entry = entries.find((entry) => entry.passwordHash === replaced);
      if (entry) return entry;
    }
    if (username !== "") return entries.find((entry) => entry.username === username);
    const entry = entries.find((entry) => entry.uuid === filled);
    if (entry) return entry;
    return current !== undefined && entries.length === 1 ? entries[0] : undefined;
  }

  /** The Entries listed for the page in `tab`, asking keefast unless they were a moment ago. */
  private async listFor(tab: number): Promise<Listed | undefined> {
    const page = await this.tabs.inspect(tab);
    if (!page) return undefined;
    const previous = this.listed.get(tab);
    if (previous?.origin === page.origin) {
      // The site's next step, such as its 2FA step, may be at the same origin.
      previous.fields = page.fields;
      return previous;
    }
    const entries = await this.client.entries(page.url, page.submitUrl);
    this.forget(tab);
    this.knownAt(tab, page.origin).entries = entries.map((entry) => this.knownEntry(entry));
    const listed: Listed = {
      origin: page.origin,
      url: page.url,
      submitUrl: page.submitUrl,
      entries,
      fields: page.fields,
      expiry: setTimeout(() => this.forget(tab), KEEP_ENTRIES_MS),
    };
    this.listed.set(tab, listed);
    return listed;
  }

  /**
   * What the extension knows of the site at `origin` in `tab`, kept a while longer. The page and
   * each frame's site in the tab are known apart; going to another site forgets them
   * ({@link navigated}).
   */
  private knownAt(tab: number, origin: string): Known {
    const key = siteKey(tab, origin);
    const previous = this.known.get(key);
    if (previous) clearTimeout(previous.expiry);
    const known: Known = previous ?? { origin, entries: [], offered: new Set() };
    known.expiry = setTimeout(() => this.known.delete(key), KNOW_ENTRIES_MS);
    this.known.set(key, known);
    return known;
  }

  private noteFilled(known: Known, uuid: string): void {
    known.filled = uuid;
    known.filledAt = Date.now();
  }

  private knownEntry({ uuid, username, password }: Entry): KnownEntry {
    return {
      uuid,
      username,
      loginHash: this.fingerprint(username, password),
      passwordHash: this.fingerprint("", password),
    };
  }

  /** A salted hash of a login, to compare it without keeping its password. */
  private fingerprint(username: string, password: string): string {
    const bytes = new TextEncoder().encode(JSON.stringify([username, password]));
    const salted = new Uint8Array(this.salt.length + bytes.length);
    salted.set(this.salt);
    salted.set(bytes, this.salt.length);
    return encodeBase64(nacl.hash(salted));
  }

  /**
   * The Entry to fill or copy without asking: the only one of `entries`, or else the one filled
   * in the tab a moment ago, as a sign-in's next steps fill the Entry its first step did, or else
   * the site's Main Entry if keefast gave it among them. A remembered UUID is a hint only:
   * keefast's Access decisions, Pairings and locks decide what it gives.
   */
  private async pickSingleOrMain(
    tab: number,
    origin: string,
    entries: Entry[],
  ): Promise<Entry | undefined> {
    if (entries.length === 1) return entries[0];
    const known = this.known.get(siteKey(tab, origin));
    if (known?.filled !== undefined && Date.now() - (known.filledAt ?? 0) < FILLED_STEPS_MS) {
      const filled = entries.find((entry) => entry.uuid === known.filled);
      if (filled) return filled;
    }
    if (entries.length > 1) {
      const mainUuid = await this.defaults.get(origin);
      if (mainUuid !== undefined) {
        return entries.find((entry) => entry.uuid === mainUuid);
      }
    }
    return undefined;
  }

  /**
   * On a site with several matching Entries and no Main Entry among them, remembers the one
   * the user picked as its Main Entry, when the user lets the extension. A Main Entry the site
   * still has is never replaced: picking another fills it for this sign-in only. A remembered
   * one keefast no longer gives the site is as good as none.
   */
  private async maybeAutoSetMain(
    origin: string,
    entries: Entry[],
    pickedUuid: string,
  ): Promise<void> {
    if (entries.length < 2) return;
    if (!(await this.defaults.autoSetOnPick())) return;
    const main = await this.defaults.get(origin);
    if (main !== undefined && entries.some((entry) => entry.uuid === main)) return;
    await this.defaults.set(origin, pickedUuid);
  }

  private forget(tab: number): void {
    drop(this.listed, tab);
  }

  /**
   * Drops at once, for every tab, the Entries keefast gave and the passwords its generator made,
   * rather than when they would expire: keefast locked, or the connection to it ended.
   */
  forgetAll(): void {
    for (const tab of [...this.listed.keys()]) drop(this.listed, tab);
    for (const tab of [...this.generated.keys()]) drop(this.generated, tab);
  }
}

/** Moves `mainUuid` to the top of `entries`, preserving the relative order of the others. */
function sortMainFirst<T extends { uuid: string }>(entries: T[], mainUuid?: string): T[] {
  if (!mainUuid) return entries;
  const index = entries.findIndex((entry) => entry.uuid === mainUuid);
  if (index <= 0) return entries;
  return [entries[index]!, ...entries.slice(0, index), ...entries.slice(index + 1)];
}

/** Drops what is kept for `key`, a tab or a site in it, before its expiry. */
function drop<K>(kept: Map<K, Kept>, key: K): void {
  const item = kept.get(key);
  if (item) clearTimeout(item.expiry);
  kept.delete(key);
}

/** The listed Entries that can fill the page: on a 2FA step, those with TOTP. */
function entriesFilling({ entries, fields }: Listed): Entry[] {
  return isTwoFactorStep(fields) ? entries.filter((entry) => entry.hasTotp) : entries;
}
