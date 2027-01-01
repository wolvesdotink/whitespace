// Feeds the player of a phone, AVPlayer or ExoPlayer, with the pieces of one
// recording. Such a player takes only an address and reads what a playlist
// names by itself. So it gets an address of this phone, where a server of
// crates/ws-native answers with the pieces that were downloaded and checked
// here (README, "The server for a phone's player").

// Installs the player that opens the native library, so it comes first.
import "@ubjs/react-native";
import { choiceOf, mostLines, type Quality, SHARE, type Size } from "./choice.ts";
import type { DerivedObject } from "./core.ts";
import {
  downloadFailure,
  type Feed,
  isMissing,
  type RecordingFailure,
  type RecordingRead,
} from "./feed.ts";
import { PieceServer } from "./generated/native/index";
import type { Playback } from "./playback.ts";

export { mostLines, type Size };

/** How often the server is asked what the player waits for, in milliseconds. */
const LOOK = 100;
/** Two positions are one place if they are less than this apart, in seconds: a player tells its own in steps. */
const SAME = 1;

export interface PhoneFeed extends Feed {
  /**
   * The player gave up `at` seconds after the beginning, as ExoPlayer does
   * when a piece takes longer than about 40 seconds. It gets its address
   * again once every download that runs has ended. If it gives up at the
   * same place once more, though it had all that it asked for and the person
   * did not jump meanwhile (`jumped`), it cannot play this.
   */
  gaveUp(at: number, jumped: boolean): void;
}

/**
 * Reads what to play and serves it. `play` hears the address for the player,
 * which belongs in no log, and where on its timeline the recording begins. It
 * hears another one when the player has to begin again at the same place: iOS
 * ended the server while the app was away, a version lacks a piece that
 * another one has, or the person chose another one. `failed` hears at most
 * once why it cannot go on, and everything has ended then.
 *
 * Of several versions it takes the one that `choiceOf` chooses for `quality`
 * once the first piece at `from` arrived, and stays with it until `choose`.
 */
export function feedPhone(
  open: (signal: AbortSignal) => Promise<RecordingRead>,
  {
    box,
    lines,
    from,
    quality,
  }: { box: () => Size; lines: number; from: () => number; quality: Quality },
  play: (address: string, begin: number) => void,
  failed: (failure: RecordingFailure) => void,
): PhoneFeed {
  const reading = new AbortController();
  let server: PieceServer | null = null;
  let look: ReturnType<typeof setInterval> | undefined;
  /** What runs, by content id. */
  const loads = new Map<
    string,
    { readonly leave: AbortController; readonly done: Promise<void> }
  >();
  /** Gives the player its address, once there is one. */
  let serve = () => {};
  let chosen = quality;
  /** Takes the version that `chosen` asks for, once the versions are read. */
  let change = () => {};
  let ended = false;
  let gaveUpAt = Number.NEGATIVE_INFINITY;
  /** Whether a piece arrived since the player got its address. */
  let isFed = false;

  const detach = () => {
    ended = true;
    reading.abort();
    clearInterval(look);
    for (const { leave } of loads.values()) leave.abort();
    server?.close();
    server = null;
  };
  const fail = (failure: RecordingFailure) => {
    if (ended) return;
    detach();
    failed(failure);
  };

  const begin = async () => {
    const read = await open(reading.signal);
    if (ended) return;
    if (read.kind === "failed") return fail(read.failure);
    const choice = choiceOf(read.versions, chosen, lines);
    let version = choice.next(0, box());

    /** Brings `object` of `of`, and answers with its size, or `null` if it does not come. */
    const bring = async (object: DerivedObject, of: Playback, signal: AbortSignal) => {
      const result = await read.load(object, signal);
      if (signal.aborted) return null;
      if (result.ok) {
        server?.put(object.contentId, result.bytes);
        isFed = true;
        return result.bytes.length;
      }
      if (!isMissing(result) || !choice.leaveOut(of)) fail(downloadFailure(result));
      else if (of === version) {
        version = choice.next(0, box());
        serve();
      }
      return null;
    };
    const load = (object: DerivedObject, of: Playback) => {
      const leave = new AbortController();
      const brought = bring(object, of, leave.signal).catch(() => {
        if (!leave.signal.aborted) fail("unreachable");
        return null;
      });
      const done = brought.then(() => void loads.delete(object.contentId));
      loads.set(object.contentId, { leave, done });
      return brought;
    };

    change = () => {
      choice.choose(chosen);
      const next = choice.next(0, box());
      if (next === version) return;
      version = next;
      for (const { leave } of loads.values()) leave.abort();
      serve();
    };

    server = PieceServer.open();
    // The first one chosen says how fast the line is, with the piece that the player needs first.
    let size: number | null = null;
    let asked = 0;
    while (size === null) {
      version = choice.next(0, box());
      const at = version.start + from();
      const { object, start, end } =
        version.segments.find((one) => one.end > at) ?? version.segments[0];
      asked = performance.now();
      const patience = setTimeout(
        () => {
          if (choice.late()) loads.get(object.contentId)?.leave.abort();
        },
        (end - start) * SHARE * 1000,
      );
      size = await load(object, version);
      clearTimeout(patience);
      if (ended) return;
    }
    choice.arrived(size, (performance.now() - asked) / 1000);
    version = choice.next(0, box());
    serve = () => {
      server ??= PieceServer.open();
      isFed = false;
      play(server.address() + version.playlist.contentId, version.start);
    };
    serve();
    look = setInterval(() => {
      const wanted = server?.wanted();
      if (wanted === undefined) {
        server = null;
        return serve();
      }
      // A jump to elsewhere gives up what it no longer needs. A player that
      // asks for nothing may only be between two tries.
      if (wanted.length > 0) {
        for (const [id, { leave }] of loads) if (!wanted.includes(id)) leave.abort();
      }
      const { playlist, init, segments } = version;
      const objects = [playlist, init, ...segments.map(({ object }) => object)];
      for (const id of wanted.filter((one) => !loads.has(one))) {
        const object = objects.find(({ contentId }) => contentId === id);
        if (object === undefined) server?.fail(id);
        else void load(object, version);
      }
    }, LOOK);
  };
  begin().catch(() => fail("unreachable"));

  return {
    gaveUp(at, jumped) {
      const isSame = !jumped && Math.abs(at - gaveUpAt) < SAME;
      const cannot = isSame && !isFed && loads.size === 0;
      gaveUpAt = at;
      void Promise.all([...loads.values()].map(({ done }) => done)).then(() => {
        if (ended) return;
        if (cannot) fail("platform");
        else serve();
      });
    },
    detach,
    choose(next) {
      chosen = next;
      change();
    },
  };
}
