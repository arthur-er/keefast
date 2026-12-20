import { beforeEach, describe, expect, it, vi } from "vitest";
import { KeefastClient, type Pairing, type Status } from "../src/keefast";
import { LiveStatus, RECHECK_MS } from "../src/live-status";
import { FakeKeefast } from "./fake-keefast";

let keefast: FakeKeefast;
let client: KeefastClient;
let shown: Status[];
let forgotten: number;
/** How many requests keefast had received each time the extension forgot. */
let askedWhenForgotten: number[];
let ready: Status[];
let now: number;
let live: LiveStatus;

/** A new service worker's: as the browser starts it, or after it stopped it. */
function start() {
  let pairings: Pairing[] = [];
  client = new KeefastClient(() => keefast.connect(), {
    load: async () => pairings,
    save: async (saved) => {
      pairings = saved;
    },
  });
  live = new LiveStatus(
    client,
    {
      show: (status) => shown.push(status),
      forget: () => {
        forgotten += 1;
        askedWhenForgotten.push(keefast.received.length);
      },
      ready: (status) => ready.push(status),
    },
    () => now,
  );
}

beforeEach(() => {
  keefast = new FakeKeefast();
  shown = [];
  forgotten = 0;
  askedWhenForgotten = [];
  ready = [];
  now = 1_000_000;
  start();
});

async function paired() {
  await client.pair();
  await live.check();
}

describe("the status shown", () => {
  it("is asked of keefast when the service worker starts, with nothing heard yet", async () => {
    keefast.locked = true;

    await live.check();

    expect(shown).toEqual(["locked"]);
    expect(live.current).toBe("locked");
  });

  it("follows keefast locking and unlocking, without being asked", async () => {
    await paired();

    keefast.lock();
    await vi.waitFor(() => expect(shown).toEqual(["paired", "locked"]));

    keefast.unlock();
    await vi.waitFor(() => expect(shown).toEqual(["paired", "locked", "paired"]));
  });

  it("follows what requests find, and shows each change once", async () => {
    await live.check();
    await client.status();
    await client.pair();
    await client.status();
    await client.pairingStatus();

    expect(shown).toEqual(["unpaired", "paired"]);
  });

  it("is not running once the connection ends, without starting a native host to ask", async () => {
    await paired();
    const connections = keefast.connections;

    keefast.disconnectAll();

    expect(shown.at(-1)).toBe("not-running");
    expect(keefast.connections).toBe(connections);
  });
});

describe("what the extension keeps of keefast's Entries", () => {
  it("is dropped the moment keefast locks, before keefast is asked anything", async () => {
    await paired();
    const asked = keefast.received.length;

    keefast.lock();
    await vi.waitFor(() => expect(forgotten).toBe(1));

    expect(askedWhenForgotten).toEqual([asked]);
  });

  it("is dropped when the connection to keefast ends", async () => {
    await paired();

    keefast.disconnectAll();

    expect(forgotten).toBe(1);
  });

  it("is dropped when one of several Vaults locks, though keefast still fills", async () => {
    await paired();

    keefast.lock();
    keefast.unlock();

    await vi.waitFor(() => expect(forgotten).toBe(1));
    await live.check();
    expect(shown).toEqual(["paired"]);
  });
});

describe("what waits for keefast to unlock", () => {
  it("is retried once keefast unlocks", async () => {
    await paired();
    keefast.lock();
    await vi.waitFor(() => expect(live.current).toBe("locked"));

    keefast.unlock();

    await vi.waitFor(() => expect(ready).toEqual(["paired"]));
  });

  it("is not retried while keefast stays ready", async () => {
    await paired();
    await client.status();

    expect(ready).toEqual([]);
  });
});

describe("checking again on a tab switch", () => {
  it("asks keefast again while it wasn't running, at most once in a while", async () => {
    keefast.running = false;
    await live.check();
    expect(shown).toEqual(["not-running"]);
    keefast.running = true;

    live.checkIfUnheard();
    expect(keefast.connections).toBe(1);

    now += RECHECK_MS;
    live.checkIfUnheard();
    await vi.waitFor(() => expect(shown).toEqual(["not-running", "unpaired"]));
    expect(keefast.connections).toBe(2);
  });

  it("asks nothing while keefast can tell the extension itself", async () => {
    await paired();
    const asked = keefast.received.length;

    now += RECHECK_MS;
    live.checkIfUnheard();
    await Promise.resolve();

    expect(keefast.received.length).toBe(asked);
  });
});

describe("after keefast quits", () => {
  /** Lets a native host started meanwhile hear keefast isn't running, and end. */
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0));

  it("starts native hosts only on tab switches, once in a while, until keefast is back", async () => {
    await paired();
    const connected = keefast.connections;
    // Native hosts started in a loop would never let the test go on: past a few, none starts.
    const connect = keefast.connect;
    keefast.connect = () => {
      if (keefast.connections > connected + 10) throw new Error("native hosts started in a loop");
      return connect();
    };

    // keefast quits: its native host ends, and a new one would find keefast isn't running.
    keefast.running = false;
    keefast.disconnectAll();
    await settle();
    expect(shown.at(-1)).toBe("not-running");
    expect(keefast.connections).toBe(connected);

    // The user switches tabs ten times every RECHECK_MS, for four of them.
    for (let switches = 1; switches <= 40; switches += 1) {
      now += RECHECK_MS / 10;
      live.checkIfUnheard();
      await settle();
    }
    expect(keefast.connections).toBe(connected + 4);
    expect(shown.at(-1)).toBe("not-running");

    keefast.running = true;
    now += RECHECK_MS;
    live.checkIfUnheard();
    await vi.waitFor(() => expect(shown.at(-1)).toBe("paired"));
    expect(keefast.connections).toBe(connected + 5);

    // The new connection hears keefast's news.
    keefast.lock();
    await vi.waitFor(() => expect(shown.at(-1)).toBe("locked"));
  });
});
