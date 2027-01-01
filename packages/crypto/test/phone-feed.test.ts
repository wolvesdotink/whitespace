// The feed of a phone's player, over the real server of crates/ws-native,
// with `fetch` in the place of the player. jest.native.config.cjs runs it.

// Opens the native library, so it comes first.
import "@ubjs/react-native";
import type { DerivedObject } from "../src/core.ts";
import type { DownloadResult } from "../src/download.ts";
import type { Quality, RecordingFailure, RecordingRead } from "../src/feed.ts";
import { PieceServer } from "../src/generated/native/index";
import { loadCrypto } from "../src/index.ts";
import { feedPhone } from "../src/phoneFeed.ts";
import type { Playback } from "../src/playback.ts";
import { hexOf } from "./helpers.ts";

const refused = (status: number | null): DownloadResult => ({
  ok: false,
  reason: "not_served",
  attempts: [{ address: "p", outcome: status === null ? "network" : "status", status }],
});
const arrived = (bytes: Uint8Array): DownloadResult => ({ ok: true, bytes, mediaType: null });

/** A video of two versions with two segments each, and what the feed did with it. */
async function setup({
  from = 0,
  wide = 640,
  quality = "automatic" as Quality,
  /** What becomes of a download, if it does not arrive at once. */
  fates = new Map<string, DownloadResult | Promise<DownloadResult>>(),
} = {}) {
  const crypto = await loadCrypto();
  const bytes = new Map<string, Uint8Array>();
  const names = new Map<string, string>();
  const object = (name: string): DerivedObject => {
    const piece = new TextEncoder().encode(name);
    const contentId = hexOf(crypto.contentId(piece));
    bytes.set(contentId, piece);
    names.set(contentId, name);
    return { contentId, playlist: name.endsWith("list"), size: piece.length, locations: [] };
  };
  const version = (name: string, width: number): Playback => ({
    ...{ bandwidth: width, width, height: width, codecs: "avc1", start: 0.5 },
    ...{ playlist: object(`${name} list`), init: object(`${name} init`) },
    segments: [
      { object: object(`${name} 0`), start: 0, end: 6 },
      { object: object(`${name} 1`), start: 6, end: 12 },
    ],
  });
  const versions = [version("small", 320), version("large", 640)] as const;
  const loaded: string[] = [];
  const left: string[] = [];
  const read: RecordingRead = {
    kind: "ready",
    versions,
    peaks: null,
    load: async ({ contentId }, signal) => {
      const name = names.get(contentId) ?? "";
      loaded.push(name);
      signal.addEventListener("abort", () => left.push(name));
      return fates.get(name) ?? arrived(bytes.get(contentId) ?? new Uint8Array());
    },
  };
  const plays: { address: string; begin: number }[] = [];
  const failures: RecordingFailure[] = [];
  const feed = feedPhone(
    async () => read,
    { box: () => ({ width: wide, height: wide }), lines: 720, from: () => from, quality },
    (address, begin) => plays.push({ address, begin }),
    (failure) => failures.push(failure),
  );
  ends.push(feed.detach);
  /** What a player gets for `name` from the address it heard last. */
  const ask = (name: string, signal: AbortSignal | null = null) => {
    const id = [...names].find(([, one]) => one === name)?.[0] ?? "";
    return fetch(new URL(id, plays.at(-1)?.address), { signal }).then(
      async (answer) => (answer.ok ? await answer.text() : answer.status),
      () => "no server",
    );
  };
  const playlistOf = (address: string | undefined) => names.get(address?.split("/").at(-1) ?? "");
  /** Lets `name` arrive once the answer is called. */
  const late = (name: string) => {
    let arrive = () => {};
    const result = new Promise<DownloadResult>((resolve) => {
      arrive = () => resolve(arrived(new TextEncoder().encode(name)));
    });
    fates.set(name, result);
    return arrive;
  };
  return { feed, fates, late, loaded, left, plays, failures, ask, playlistOf };
}

const ends: (() => void)[] = [];
afterEach(() => {
  for (const end of ends.splice(0)) end();
  jest.restoreAllMocks();
});

/** Waits for `what` for five seconds or a little more. */
async function until(what: () => boolean) {
  let left = 1000;
  while (!what()) {
    if (left-- === 0) throw new Error(`not in time: ${what}`);
    await new Promise((resolve) => setTimeout(resolve, 5));
  }
}

test("a player gets the version that the line carries and the box shows, piece by piece", async () => {
  const large = await setup({ from: 6 });
  await until(() => large.plays.length === 1);
  // The piece it goes on from told how fast the line is.
  expect(large.loaded).toEqual(["small 1"]);
  expect(large.plays[0]?.begin).toBe(0.5);
  expect(large.playlistOf(large.plays[0]?.address)).toBe("large list");
  for (const name of ["large list", "large init", "large 1"]) {
    expect(await large.ask(name)).toBe(name);
  }
  // What this version does not name, the player gets from nowhere.
  expect(await large.ask("small init")).toBe(502);

  const small = await setup({ wide: 300 });
  await until(() => small.plays.length === 1);
  expect(small.playlistOf(small.plays[0]?.address)).toBe("small list");
  expect(await small.ask("small 0")).toBe("small 0");
  // It was there already.
  expect(small.loaded).toEqual(["small 0"]);
});

test("somebody chooses another version while it plays, and the best one before it does", async () => {
  const { feed, plays, playlistOf } = await setup();
  await until(() => plays.length === 1);
  feed.choose(320);
  expect(playlistOf(plays[1]?.address)).toBe("small list");
  // The same version again changes nothing.
  feed.choose("sparing");
  expect(plays).toHaveLength(2);

  const best = await setup({ wide: 300, quality: "best" });
  await until(() => best.plays.length === 1);
  expect(best.loaded).toEqual(["large 0"]);
  expect(best.playlistOf(best.plays[0]?.address)).toBe("large list");
});

test("a choice does not wait for a piece of the version before", async () => {
  let leave = (_: DownloadResult) => {};
  const hangs = new Promise<DownloadResult>((resolve) => {
    leave = resolve;
  });
  const fates = new Map([["large 0", hangs]]);
  const { feed, loaded, left, plays, playlistOf } = await setup({ quality: "best", fates });
  await until(() => loaded.length === 1);
  feed.choose(320);
  expect(left).toEqual(["large 0"]);
  leave(refused(null));
  await until(() => plays.length === 1);
  expect(loaded).toEqual(["large 0", "small 0"]);
  expect(playlistOf(plays[0]?.address)).toBe("small list");
});

test("a version without a piece gives way to one that has it", async () => {
  const { fates, plays, failures, ask, playlistOf } = await setup();
  fates.set("large 1", refused(404));
  await until(() => plays.length === 1);
  void ask("large 1");
  await until(() => plays.length === 2);
  expect(playlistOf(plays[1]?.address)).toBe("small list");
  expect(await ask("small 1")).toBe("small 1");
  expect(failures).toEqual([]);
});

test("a piece that cannot be had now ends everything, and says why once", async () => {
  const { fates, plays, failures, ask } = await setup();
  await until(() => plays.length === 1);
  fates.set("large 0", refused(null));
  fates.set("large 1", refused(null));
  await Promise.all([ask("large 0"), ask("large 1")]);
  expect(failures).toEqual(["unreachable"]);
  expect(await ask("large init")).toBe("no server");
});

test("a player that gave up waits for the piece, and cannot play what it has if it gives up there again", async () => {
  const { feed, late, loaded, plays, failures, ask } = await setup();
  await until(() => plays.length === 1);
  const arrive = late("large 1");
  const player = new AbortController();
  const gone = ask("large 1", player.signal);
  await until(() => loaded.includes("large 1"));
  player.abort();
  await gone;
  feed.gaveUp(4, false);
  await new Promise((resolve) => setImmediate(resolve));
  expect(plays).toHaveLength(1);
  arrive();
  await until(() => plays.length === 2);
  expect(plays[1]).toEqual(plays[0]);
  expect(await ask("large 1")).toBe("large 1");
  expect(loaded).toEqual(["small 0", "large 1"]);
  feed.gaveUp(4.2, false);
  await until(() => failures.length === 1);
  expect(failures).toEqual(["platform"]);
});

test("a player that gives up on a slow line goes on after a jump back, and while pieces come", async () => {
  const { feed, late, loaded, plays, failures, ask } = await setup();
  await until(() => plays.length === 1);
  const givesUp = async (at: number, jumped = false) => {
    const before = plays.length;
    feed.gaveUp(at, jumped);
    await until(() => plays.length > before || failures.length > 0);
    expect(failures).toEqual([]);
  };
  await givesUp(8);
  await givesUp(2);
  // The person went elsewhere and came back.
  await givesUp(2, true);
  // One piece came, and the next one is still on its way.
  await ask("large 0");
  await givesUp(2);
  const arrive = late("large 1");
  void ask("large 1");
  await until(() => loaded.includes("large 1"));
  const waits = givesUp(2);
  arrive();
  await waits;
});

test("a jump gives up the piece that the player no longer asks for", async () => {
  const { late, loaded, left, plays, ask } = await setup();
  await until(() => plays.length === 1);
  late("large 0");
  const player = new AbortController();
  void ask("large 0", player.signal);
  await until(() => loaded.includes("large 0"));
  player.abort();
  expect(await ask("large 1")).toBe("large 1");
  late("large init");
  void ask("large init");
  await until(() => left.includes("large 0"));
  expect(left).toEqual(["large 0"]);
});

test("a feed that was taken away says nothing more", async () => {
  const [play, failed] = [jest.fn(), jest.fn()];
  const feed = feedPhone(
    (signal) =>
      new Promise((_, reject) => signal.addEventListener("abort", () => reject(new Error("left")))),
    { box: () => ({ width: 1, height: 1 }), lines: 720, from: () => 0, quality: "automatic" },
    play,
    failed,
  );
  feed.detach();
  await new Promise((resolve) => setImmediate(resolve));
  expect([play, failed].flatMap((one) => one.mock.calls)).toEqual([]);
});

test("a server that the system ended gives way to a new one", async () => {
  const { plays, ask } = await setup();
  await until(() => plays.length === 1);
  jest.spyOn(PieceServer.prototype, "wanted").mockReturnValueOnce(undefined);
  await until(() => plays.length === 2);
  expect(plays[1]?.address).not.toBe(plays[0]?.address);
  expect(await ask("large 0")).toBe("large 0");
});
