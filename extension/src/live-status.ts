// keefast's status as the extension shows it everywhere at once: on the toolbar button, in the
// popup if it is open, and to the Field icon tooltips waiting for keefast to unlock. It follows
// keefast's news, a Vault locking or unlocking (ADR 0003), the connection ending, and what every
// request finds out, and drops what the extension keeps of keefast's Entries the moment keefast
// locks or goes, rather than when it would expire. It asks keefast nothing secret and nothing
// about any site.
import type { KeefastClient, Status } from "./keefast";

/**
 * How long after asking keefast its status, while the extension can't hear from keefast (it
 * wasn't running), before a tab switch asks again: keefast says nothing when it starts.
 */
export const RECHECK_MS = 10_000;

export interface LiveStatusShows {
  /** Shows a status that changed: on the toolbar button, and to the popup. */
  show(status: Status): void;
  /** Drops the Entries and generated passwords the extension keeps from keefast. */
  forget(): void;
  /** keefast became ready to fill after it wasn't (unlocked, or started): retry what waited. */
  ready(status: Status): void;
}

export class LiveStatus {
  private status?: Status;
  private checking?: Promise<void>;
  private checkAgain = false;
  private lastCheck = -Infinity;

  constructor(
    private readonly client: Pick<KeefastClient, "status" | "onEvent">,
    private readonly shows: LiveStatusShows,
    private readonly now: () => number = () => Date.now(),
  ) {
    client.onEvent((event) => {
      switch (event.type) {
        case "status":
          return this.found(event.status);
        case "locked":
          // Before asking: nothing kept should outlive the lock a moment longer.
          this.shows.forget();
          return void this.check();
        case "unlocked":
          return void this.check();
        case "disconnected":
          // Not asked again: asking would start a native host only to hear it isn't running.
          this.shows.forget();
          return this.found("not-running");
      }
    });
  }

  /** The status last found, if any yet. */
  get current(): Status | undefined {
    return this.status;
  }

  /**
   * Asks keefast its status, which connects to it, so its news reaches the extension from then
   * on. One check at a time: asked again meanwhile, it checks once more after.
   */
  check(): Promise<void> {
    if (this.checking) {
      this.checkAgain = true;
      return this.checking;
    }
    this.checking = (async () => {
      do {
        this.checkAgain = false;
        this.lastCheck = this.now();
        // What it finds comes as a status event. A failure says nothing about the status.
        await this.client.status().catch(() => undefined);
      } while (this.checkAgain);
    })().finally(() => {
      this.checking = undefined;
    });
    return this.checking;
  }

  /**
   * Checks again if keefast can't tell the extension itself, as when it wasn't running, at most
   * once every {@link RECHECK_MS}: for the user switching tabs.
   */
  checkIfUnheard(): void {
    if (this.status !== undefined && this.status !== "not-running") return;
    if (this.now() - this.lastCheck < RECHECK_MS) return;
    void this.check();
  }

  private found(status: Status): void {
    const before = this.status;
    if (status === before) return;
    this.status = status;
    this.shows.show(status);
    const ready = (s?: Status) => s === "paired" || s === "unpaired";
    if (before !== undefined && !ready(before) && ready(status)) this.shows.ready(status);
  }
}
