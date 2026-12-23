// The one owner of downloaded images: one download per signed image for all
// screens, a few at a time and a few per provider, stopped when the image
// leaves every screen, kept within its budget without dropping what is on
// screen, and gone with the session.

import type { ImageRead, PostImage } from "../images/read";
import { DOWNLOADS_AT_ONCE, DOWNLOADS_PER_PROVIDER, ImageStore } from "../state/images";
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
  expect(store.stateOf(photo("c1"))).toEqual({ kind: "loading" });
  shown(calls[0] as Call);
  await flush();
  expect(store.stateOf(photo("c1"))).toEqual({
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
  expect(store.stateOf(photo("c1")).kind).toBe("shown");
});

it("tries again only after a failure another try can change", async () => {
  const { store, calls } = harness();
  store.want(photo("c1"));
  store.want(photo("c2"));
  calls[0]?.settle({ kind: "failed", failure: "unreachable" });
  calls[1]?.settle({ kind: "failed", failure: "altered" });
  await flush();
  expect(store.stateOf(photo("c1"))).toEqual({
    kind: "failed",
    failure: "unreachable",
    retry: true,
  });
  expect(store.stateOf(photo("c2"))).toEqual({ kind: "failed", failure: "altered", retry: false });
  store.retry(photo("c2"));
  store.retry(photo("c1"));
  expect(calls.map((call) => call.image.original)).toEqual(["c1", "c2", "c1"]);
  expect(store.stateOf(photo("c1"))).toEqual({ kind: "loading" });
});

it("takes a download that threw for an image it could not reach", async () => {
  const store = new ImageStore(async () => {
    throw new Error("a bug below");
  });
  store.want(photo("c1"));
  await flush();
  expect(store.stateOf(photo("c1"))).toEqual({
    kind: "failed",
    failure: "unreachable",
    retry: true,
  });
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
  expect(store.stateOf(photo("c2"))).toEqual({ kind: "waiting" });
  expect(store.stateOf(photo("c1")).kind).toBe("shown");
  // Back on screen: fetched again.
  store.want(photo("c2"));
  expect(calls.map((call) => call.image.original)).toEqual(["c1", "c2", "c3", "c2"]);
});

it("drops the image that left the screen first when a new one goes over the budget, and keeps the one that left later", async () => {
  // Room for two images of 4096 bytes.
  const { store, calls, released, shown } = harness({ budget: 8192 });
  const older = store.want(photo("c1"));
  const newer = store.want(photo("c2"));
  for (const call of calls) shown(call);
  await flush();
  older();
  newer();
  // Both idle and within the budget: both stay.
  expect(released).toEqual([]);
  store.want(photo("c3"));
  shown(calls[2] as Call);
  await flush();
  expect(released).toEqual(["blob:c1"]);
  expect(store.stateOf(photo("c1"))).toEqual({ kind: "waiting" });
  expect(store.stateOf(photo("c2")).kind).toBe("shown");
  expect(store.stateOf(photo("c3")).kind).toBe("shown");
});

it("keeps an image on screen within the budget without releasing its address", async () => {
  const { store, calls, released, shown } = harness();
  const leave = store.want(photo("c1"));
  shown(calls[0] as Call);
  await flush();
  leave();
  store.want(photo("c1"));
  expect(released).toEqual([]);
  expect(store.stateOf(photo("c1")).kind).toBe("shown");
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
  expect(store.stateOf(photo("c1"))).toEqual({ kind: "waiting" });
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

describe("two posts that name one content id", () => {
  // Manifests are public: a hostile author can sign someone else's content
  // id with a provider of their own that serves other bytes, or with
  // another type or size.
  const honest = () => photo("c1");
  const hostile = (): PostImage => ({
    ...photo("c1"),
    mediaType: "image/png",
    locations: ["e".repeat(64)],
  });

  it("keeps a failure of the hostile post from the honest one, whose own providers are asked", async () => {
    const { store, calls } = harness();
    store.want(hostile());
    calls[0]?.settle({ kind: "failed", failure: "altered" });
    await flush();
    store.want(honest());
    expect(calls.map((call) => call.image.locations)).toEqual([
      hostile().locations,
      honest().locations,
    ]);
    expect(store.stateOf(honest())).toEqual({ kind: "loading" });
    expect(store.stateOf(hostile())).toEqual({ kind: "failed", failure: "altered", retry: false });
  });

  it("reads the hostile post through its own providers and type when the honest one is shown", async () => {
    const { store, calls, shown } = harness();
    store.want(honest());
    shown(calls[0] as Call);
    await flush();
    store.want(hostile());
    expect(calls.map((call) => call.image)).toEqual([honest(), hostile()]);
    calls[1]?.settle({ kind: "failed", failure: "undecodable" });
    await flush();
    expect(store.stateOf(hostile())).toEqual({
      kind: "failed",
      failure: "undecodable",
      retry: false,
    });
    expect(store.stateOf(honest()).kind).toBe("shown");
  });
});

describe("downloads per provider", () => {
  /**
   * A store whose reads take the store's leave for their first provider
   * before they fetch, as `downloadImage` does, and give it back when they
   * end. `fetching` lists the images whose provider is being asked.
   */
  function gated() {
    const fetching: string[] = [];
    const answers = new Map<string, (read: ImageRead) => void>();
    const store = new ImageStore(async (image, signal, gate) => {
      const giveBack = await gate(image.locations[0] ?? "", false, signal);
      if (signal.aborted) {
        giveBack?.("stopped");
        return { kind: "aborted" };
      }
      fetching.push(image.original);
      const read = await new Promise<ImageRead>((settle) => {
        answers.set(image.original, settle);
        signal.addEventListener("abort", () => settle({ kind: "aborted" }));
      });
      fetching.splice(fetching.indexOf(image.original), 1);
      giveBack?.("failed");
      return read;
    });
    const at = (provider: string, original: string): PostImage => ({
      ...photo(original),
      locations: [provider.repeat(64)],
    });
    const fail = async (original: string) => {
      answers.get(original)?.({ kind: "failed", failure: "unreachable" });
      await flush();
    };
    return { store, fetching, at, fail };
  }

  it("fetches another provider's image while one provider holds its own back", async () => {
    const { store, fetching, at, fail } = gated();
    for (const id of ["a1", "a2", "a3"]) store.want(at("a", id));
    store.want(at("b", "b1"));
    await flush();
    expect(fetching).toEqual(["a1", "a2", "b1"]);
    expect(store.stateOf(at("a", "a3"))).toEqual({ kind: "loading" });
    await fail("a1");
    expect(fetching).toEqual(["a2", "b1", "a3"]);
  });

  it(`asks one provider for at most ${DOWNLOADS_PER_PROVIDER} and all for at most ${DOWNLOADS_AT_ONCE} at once`, async () => {
    const { store, fetching, at, fail } = gated();
    for (const provider of ["a", "b", "c", "d"]) {
      for (const n of [1, 2, 3]) store.want(at(provider, `${provider}${n}`));
    }
    await flush();
    expect(fetching).toEqual(["a1", "a2", "b1", "b2", "c1", "c2"]);
    // The first in line whose provider has room goes next.
    await fail("b1");
    expect(fetching).toEqual(["a1", "a2", "b2", "c1", "c2", "b3"]);
    await fail("a1");
    expect(fetching).toEqual(["a2", "b2", "c1", "c2", "b3", "a3"]);
  });

  it("gives a provider's slot back when its image leaves the screen, and drops one that left while it waited", async () => {
    const { store, fetching, at } = gated();
    const leave = ["a1", "a2", "a3", "a4"].map((id) => store.want(at("a", id)));
    await flush();
    expect(fetching).toEqual(["a1", "a2"]);
    leave[2]?.();
    leave[0]?.();
    await flush();
    expect(fetching).toEqual(["a2", "a4"]);
  });
});
