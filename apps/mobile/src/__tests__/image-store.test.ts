// The one owner of downloaded images: one download per content id for all
// screens, a few at a time, stopped when the image leaves every screen,
// kept within its budget without dropping what is on screen, and gone with
// the session.

import type { ImageRead, PostImage } from "../images/read";
import { DOWNLOADS_AT_ONCE, ImageStore } from "../state/images";
import { photo } from "../testing/memoryApi";

type Call = {
  readonly image: PostImage;
  readonly signal: AbortSignal;
  readonly settle: (read: ImageRead) => void;
};

/** A store whose downloads the test settles by hand, and what each released. */
function harness(options: { budget?: number } = {}) {
  const calls: Call[] = [];
  const released: string[] = [];
  const store = new ImageStore(
    (image, signal) =>
      new Promise<ImageRead>((settle) => {
        calls.push({ image, signal, settle });
      }),
    options,
  );
  const shown = (call: Call, bytes = 4096): void =>
    call.settle({
      kind: "shown",
      image: {
        uri: `blob:${call.image.original}`,
        width: 800,
        height: 1000,
        bytes,
        release: () => released.push(`blob:${call.image.original}`),
      },
      hintsFit: true,
    });
  return { store, calls, released, shown };
}

const flush = () => new Promise<void>((resolve) => setImmediate(resolve));

it("downloads an image once for every screen that shows it", async () => {
  const { store, calls, shown } = harness();
  const feed = store.want(photo("c1"));
  const page = store.want(photo("c1"));
  expect(calls).toHaveLength(1);
  expect(store.stateOf("c1")).toEqual({ kind: "loading" });
  shown(calls[0] as Call);
  await flush();
  expect(store.stateOf("c1")).toEqual({
    kind: "shown",
    uri: "blob:c1",
    width: 800,
    height: 1000,
    hintsFit: true,
  });
  feed();
  page();
  store.want(photo("c1"));
  expect(calls).toHaveLength(1);
});

it(`runs at most ${DOWNLOADS_AT_ONCE} downloads at once, in the order the images were wanted`, async () => {
  const { store, calls, shown } = harness();
  for (const id of ["c1", "c2", "c3", "c4", "c5"]) store.want(photo(id));
  expect(calls.map((call) => call.image.original)).toEqual(["c1", "c2", "c3"]);
  expect(store.stateOf("c4")).toEqual({ kind: "waiting" });
  shown(calls[1] as Call);
  await flush();
  expect(calls.map((call) => call.image.original)).toEqual(["c1", "c2", "c3", "c4"]);
});

it("stops a download whose image left every screen, and starts it again when it comes back", async () => {
  const { store, calls, shown } = harness();
  const feed = store.want(photo("c1"));
  const page = store.want(photo("c1"));
  feed();
  expect(calls[0]?.signal.aborted).toBe(false);
  page();
  page();
  expect(calls[0]?.signal.aborted).toBe(true);
  // Back on screen before the stopped download answered.
  store.want(photo("c1"));
  calls[0]?.settle({ kind: "aborted" });
  await flush();
  expect(calls).toHaveLength(2);
  expect(calls[1]?.signal.aborted).toBe(false);
  shown(calls[1] as Call);
  await flush();
  expect(store.stateOf("c1").kind).toBe("shown");
});

it("never starts an image that left the screen while it waited", async () => {
  const { store, calls, shown } = harness();
  for (const id of ["c1", "c2", "c3"]) store.want(photo(id));
  const leave = store.want(photo("c4"));
  leave();
  shown(calls[0] as Call);
  await flush();
  expect(calls.map((call) => call.image.original)).toEqual(["c1", "c2", "c3"]);
  expect(store.stateOf("c4")).toEqual({ kind: "waiting" });
});

it("tries again only after a failure another try can change", async () => {
  const { store, calls } = harness();
  store.want(photo("c1"));
  store.want(photo("c2"));
  calls[0]?.settle({ kind: "failed", failure: "unreachable" });
  calls[1]?.settle({ kind: "failed", failure: "altered" });
  await flush();
  expect(store.stateOf("c1")).toEqual({ kind: "failed", failure: "unreachable", retry: true });
  expect(store.stateOf("c2")).toEqual({ kind: "failed", failure: "altered", retry: false });
  store.retry("c2");
  store.retry("c1");
  expect(calls.map((call) => call.image.original)).toEqual(["c1", "c2", "c1"]);
  expect(store.stateOf("c1")).toEqual({ kind: "loading" });
});

it("takes a download that threw for an image it could not reach", async () => {
  const store = new ImageStore(async () => {
    throw new Error("a bug below");
  });
  store.want(photo("c1"));
  await flush();
  expect(store.stateOf("c1")).toEqual({ kind: "failed", failure: "unreachable", retry: true });
});

it("drops the images that left the screen longest ago once it holds more than its budget, never one on screen", async () => {
  // Room for two images of 4096 bytes.
  const { store, calls, released, shown } = harness({ budget: 8192 });
  const leave = ["c1", "c2", "c3"].map((id) => store.want(photo(id)));
  for (const call of calls) shown(call);
  await flush();
  // Three on screen: over the budget, and nothing goes.
  expect(store.heldBytes).toBe(3 * 4096);
  expect(released).toEqual([]);
  leave[1]?.();
  leave[0]?.();
  expect(released).toEqual(["blob:c2"]);
  expect(store.stateOf("c2")).toEqual({ kind: "waiting" });
  expect(store.stateOf("c1").kind).toBe("shown");
  // Back on screen: fetched again.
  store.want(photo("c2"));
  expect(calls.map((call) => call.image.original)).toEqual(["c1", "c2", "c3", "c2"]);
});

it("keeps an image on screen within the budget without releasing its address", async () => {
  const { store, calls, released, shown } = harness();
  const leave = store.want(photo("c1"));
  shown(calls[0] as Call);
  await flush();
  leave();
  store.want(photo("c1"));
  expect(released).toEqual([]);
  expect(store.stateOf("c1").kind).toBe("shown");
});

it("stops every download and releases every image when the session ends", async () => {
  const { store, calls, released, shown } = harness();
  store.want(photo("c1"));
  store.want(photo("c2"));
  shown(calls[0] as Call);
  await flush();
  store.end();
  expect(released).toEqual(["blob:c1"]);
  expect(calls[1]?.signal.aborted).toBe(true);
  expect(store.stateOf("c1")).toEqual({ kind: "waiting" });
  expect(store.heldBytes).toBe(0);
  // A download that answers after the end gives its image back at once.
  shown(calls[1] as Call);
  await flush();
  expect(released).toEqual(["blob:c1", "blob:c2"]);
  // Nothing more is fetched.
  store.want(photo("c3"));
  store.end();
  expect(calls).toHaveLength(2);
});
