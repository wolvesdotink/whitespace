// The images of posts as a person meets them in the feed and on an account
// page: fetched only near the screen and through the one image store, in
// the signed frame before the bytes arrive, named by their alt text, with
// words for every failure, and several of them in one set.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { Dimensions, I18nManager, PixelRatio } from "react-native";
import { FeedScreen } from "../feed/FeedScreen";
import type { ImageFailure, ImageRead } from "../images/read";
import { swipeStep } from "../page/PostImages";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { deferred, imagePost, memoryApi, photo, profileOf, type World } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const B = "b".repeat(32);
const hidden = { includeHiddenElements: true };

/** Five posts of one image each, c0 newest; then a set of five images. */
function world(extra: Partial<World> = {}): Partial<World> {
  const singles = [0, 1, 2, 3, 4].map((i) =>
    imagePost(`p${i}`, B, [`Post ${i}.`, photo(`c${i}`)], 1_800_000_900 - i),
  );
  const set = imagePost(
    "set",
    B,
    ["A walk.", ...[0, 1, 2, 3, 4].map((i) => photo(`s${i}`, 1, `Step ${i + 1}.`))],
    1_800_000_000,
  );
  return {
    profiles: new Map([[B, profileOf(B, "walker", "Walker")]]),
    posts: new Map([[B, [...singles, set]]]),
    following: [B],
    ...extra,
  };
}

async function renderFeed(api: AccountApi) {
  await renderScreens(api, { index: () => <FeedScreen api={api} /> }, "/");
  await screen.findByText("Post 0.");
}

/** Tells the list which rows are on screen, as it does after a layout or a scroll. */
async function onScreen(first: number, last: number, testID = "home-feed") {
  const viewableItems = Array.from({ length: last - first + 1 }, (_, i) => ({ index: first + i }));
  await fireEvent(screen.getByTestId(testID), "viewableItemsChanged", {
    viewableItems,
    changed: [],
  });
}

const fetched = (memory: ReturnType<typeof memoryApi>) =>
  memory.requests.filter((request) => request.startsWith("GET /v1/objects/"));

/** The address the bytes view of the photo with this test id draws. */
function drawn(testID: string): string | undefined {
  const node = screen.queryByTestId(`${testID}-bytes`, hidden);
  const sources: unknown = node?.props["source"];
  return Array.isArray(sources) ? (sources[0] as { uri?: string }).uri : undefined;
}

it("fetches no image before the list says which posts are on screen, then only those near them", async () => {
  const memory = memoryApi(world());
  await renderFeed(memory.api);
  expect(fetched(memory)).toEqual([]);
  await onScreen(0, 0);
  // The post on screen and two after it.
  expect(fetched(memory)).toEqual([
    "GET /v1/objects/c0",
    "GET /v1/objects/c1",
    "GET /v1/objects/c2",
  ]);
});

it("fetches the image of the post one row above the screen, and none further up", async () => {
  const memory = memoryApi(world());
  await renderFeed(memory.api);
  await onScreen(2, 2);
  expect(fetched(memory)).toEqual([
    "GET /v1/objects/c1",
    "GET /v1/objects/c2",
    "GET /v1/objects/c3",
    "GET /v1/objects/c4",
  ]);
});

it("renders again only the posts whose nearness changed when what shows changes", async () => {
  const memory = memoryApi(world());
  await renderFeed(memory.api);
  await onScreen(0, 1);
  const images = storesFor(memory.api).images;
  const read = jest.spyOn(images, "stateOf");
  // The rows on screen change; only p3 leaves the posts near them.
  await onScreen(0, 0);
  expect(new Set(read.mock.calls.map(([image]) => image.original))).toEqual(new Set(["c3"]));
});

it("holds the signed frame with the hub's blur until the bytes arrive, then draws them in it", async () => {
  const arrival = deferred<ImageRead>();
  const memory = memoryApi(world({ images: new Map([["c0", () => arrival.promise]]) }));
  await renderFeed(memory.api);
  await onScreen(0, 0);
  expect(screen.getByTestId("images-p0-1", hidden)).toHaveStyle({ aspectRatio: 4 / 5 });
  expect(screen.getByTestId("images-p0-1-image", hidden)).toHaveStyle({
    backgroundColor: "#6b7a5e",
  });
  expect(screen.getByTestId("images-p0-1-placeholder", hidden)).toBeTruthy();
  expect(drawn("images-p0-1")).toBeUndefined();
  await act(async () =>
    arrival.resolve({
      kind: "shown",
      image: { uri: "blob:c0", width: 800, height: 1000, bytes: 4096, release: () => {} },
      hintsFit: true,
    }),
  );
  expect(drawn("images-p0-1")).toBe("blob:c0");
  expect(screen.getByTestId("images-p0-1", hidden)).toHaveStyle({ aspectRatio: 4 / 5 });
  // Drawn at its decoded size, which the frame caps.
  expect(screen.getByTestId("images-p0-1-bytes", hidden)).toHaveStyle({ width: 800, height: 1000 });
  // The hints agree with the decoded size, so the blur stays behind the photo.
  expect(screen.getByTestId("images-p0-1-placeholder", hidden)).toBeTruthy();
});

it("drops the hub's hints once the decoded image disagrees with them", async () => {
  const shown: ImageRead = {
    kind: "shown",
    image: { uri: "blob:c0", width: 640, height: 640, bytes: 4096, release: () => {} },
    hintsFit: false,
  };
  const memory = memoryApi(world({ images: new Map([["c0", shown]]) }));
  await renderFeed(memory.api);
  await onScreen(0, 0);
  expect(drawn("images-p0-1")).toBe("blob:c0");
  expect(screen.getByTestId("images-p0-1-image", hidden)).not.toHaveStyle({
    backgroundColor: "#6b7a5e",
  });
  expect(screen.queryByTestId("images-p0-1-placeholder", hidden)).toBeNull();
  // The post whose image has not arrived keeps its blur.
  expect(screen.getByTestId("images-p1-1-placeholder", hidden)).toBeTruthy();
});

it.each<[ImageFailure, string, boolean]>([
  ["unreachable", en["image.failed.unreachable"], true],
  ["away", en["image.failed.away"], false],
  ["altered", en["image.failed.altered"], false],
  ["unlisted", en["image.failed.unlisted"], false],
  ["format", en["image.failed.format"], false],
  ["undecodable", en["image.failed.undecodable"], false],
  ["too_large", en["image.failed.tooLarge"], false],
  ["platform", en["image.failed.platform"], false],
])("says in words why an image is not shown: %s", async (failure, words, again) => {
  const memory = memoryApi(world({ images: new Map([["c0", { kind: "failed", failure }]]) }));
  await renderFeed(memory.api);
  await onScreen(0, 0);
  expect(await screen.findByText(words)).toBeOnTheScreen();
  // The photo keeps its name for a screen reader.
  expect(screen.getAllByRole("img", { name: "A photo." }).length).toBeGreaterThan(0);
  const tryAgain = screen.queryByRole("button", { name: en["common.tryAgain"] });
  expect(tryAgain !== null).toBe(again);
  if (tryAgain !== null) {
    memory.world.images.delete("c0");
    await fireEvent.press(tryAgain);
    expect(fetched(memory).filter((request) => request.endsWith("/c0"))).toHaveLength(2);
    expect(screen.queryByText(words)).toBeNull();
  }
});

it("names an image without alt text as one", async () => {
  const memory = memoryApi(
    world({
      posts: new Map([[B, [imagePost("p", B, [photo("c0", 1, "")], 1_800_000_000)]]]),
    }),
  );
  await renderScreens(memory.api, { index: () => <FeedScreen api={memory.api} /> }, "/");
  expect(
    await screen.findByRole("img", { name: en["timeline.imageWithoutAlt"] }),
  ).toBeOnTheScreen();
});

it("shows a set one image at a time, fetches the one shown and its neighbours, and moves round with the buttons", async () => {
  const memory = memoryApi(world());
  await renderFeed(memory.api);
  // The set is the sixth row.
  await onScreen(5, 5);
  expect(screen.getByText("Image 1 of 5")).toBeOnTheScreen();
  expect(screen.getByRole("img", { name: "Step 1." })).toBeOnTheScreen();
  const set = fetched(memory).filter((request) => request.includes("/s"));
  expect(set.sort()).toEqual(["GET /v1/objects/s0", "GET /v1/objects/s1", "GET /v1/objects/s4"]);
  // The frame is the first image's, whatever image shows.
  await fireEvent.press(screen.getByRole("button", { name: en["image.next"] }));
  expect(screen.getByText("Image 2 of 5")).toBeOnTheScreen();
  expect(screen.getByRole("img", { name: "Step 2." })).toBeOnTheScreen();
  expect(fetched(memory)).toContain("GET /v1/objects/s2");
  await fireEvent.press(screen.getByRole("button", { name: en["image.previous"] }));
  await fireEvent.press(screen.getByRole("button", { name: en["image.previous"] }));
  expect(screen.getByText("Image 5 of 5")).toBeOnTheScreen();
  expect(screen.getByRole("img", { name: "Step 5." })).toBeOnTheScreen();
  expect(screen.getByText("Image 5 of 5").props["aria-live"]).toBe("polite");
});

it("opens an image alone with its description, turns to the others there, and leaves the set at the last one", async () => {
  await renderFeed(memoryApi(world()).api);
  await onScreen(5, 5);
  const [enlarge] = screen.getAllByRole("button", { name: en["image.enlarge"] }).slice(-1);
  if (enlarge === undefined) throw new Error("no image opens");
  await fireEvent.press(enlarge);
  const viewer = within(await screen.findByTestId("photo-viewer"));
  expect(viewer.getByText("Step 1.")).toBeOnTheScreen();
  await fireEvent.press(viewer.getByRole("button", { name: en["image.previous"] }));
  expect(viewer.getByRole("img", { name: "Step 5." })).toBeOnTheScreen();
  expect(viewer.getByText("Step 5.")).toBeOnTheScreen();
  await fireEvent.press(viewer.getByRole("button", { name: en["image.close"] }));
  expect(screen.queryByTestId("photo-viewer")).toBeNull();
  expect(screen.getByText("Image 5 of 5")).toBeOnTheScreen();
});

it("loads the smaller version that fills the frame, and the original once the photo is opened alone", async () => {
  // The frame is 576 points wide, 720 by the signed ratio of 4:5.
  const version = (contentId: string, width: number, height: number) =>
    ({ original: "c", contentId, size: 9, mediaType: 1, width, height, locations: [] }) as const;
  const versions = [version("large", 1152, 1440), version("small", 576, 720)];
  const original = deferred<ImageRead>();
  const memory = memoryApi({
    ...world(),
    posts: new Map([[B, [imagePost("p", B, ["Post 0.", { ...photo("c"), versions }], 1)]]]),
    images: new Map([["c", () => original.promise]]),
  });
  const density = jest.spyOn(PixelRatio, "get").mockReturnValue(1);
  const window = Dimensions.get("window");
  try {
    await renderFeed(memory.api);
    await onScreen(0, 0);
    expect(fetched(memory)).toEqual(["GET /v1/objects/small"]);
    expect(drawn("images-p-1")).toBe("memory:small");
    await fireEvent.press(screen.getByRole("button", { name: en["image.enlarge"] }));
    expect(fetched(memory)).toEqual(["GET /v1/objects/small", "GET /v1/objects/c"]);
    expect(drawn("photo-viewer-photo")).toBe("memory:small");
    await act(async () => {
      const image = { uri: "memory:c", width: 1728, height: 2160, bytes: 9, release: () => {} };
      original.resolve({ kind: "shown", image, hintsFit: true });
    });
    expect(drawn("photo-viewer-photo")).toBe("memory:c");
    // A sharper screen would take the large version, but the original is there.
    await fireEvent.press(screen.getByRole("button", { name: en["image.close"] }));
    density.mockReturnValue(2);
    await act(async () => Dimensions.set({ window: { ...window, width: 1000 } }));
    expect(drawn("images-p-1")).toBe("memory:c");
    expect(fetched(memory)).toHaveLength(2);
  } finally {
    density.mockRestore();
    await act(async () => Dimensions.set({ window }));
  }
});

it("draws a set that names one image twice at both places, from one download", async () => {
  const twice = imagePost(
    "twice",
    B,
    ["Twice.", photo("d", 1, "First look."), photo("d", 1, "Second look.")],
    1_800_000_950,
  );
  const memory = memoryApi({
    profiles: new Map([[B, profileOf(B, "walker", "Walker")]]),
    posts: new Map([[B, [twice]]]),
    following: [B],
  });
  const errors = jest.spyOn(console, "error");
  try {
    await renderScreens(memory.api, { index: () => <FeedScreen api={memory.api} /> }, "/");
    await screen.findByText("Twice.");
    await onScreen(0, 0);
    expect(screen.getByRole("img", { name: "First look." })).toBeOnTheScreen();
    expect(drawn("images-twice-1-photo")).toBe("memory:d");
    await fireEvent.press(screen.getByRole("button", { name: en["image.next"] }));
    expect(screen.getByRole("img", { name: "Second look." })).toBeOnTheScreen();
    expect(drawn("images-twice-1-photo")).toBe("memory:d");
    expect(fetched(memory)).toEqual(["GET /v1/objects/d"]);
    expect(errors).not.toHaveBeenCalled();
  } finally {
    errors.mockRestore();
  }
});

describe("a swipe of a set", () => {
  it.each([
    { layout: "left to right", rightToLeft: false, next: -41, previous: 41 },
    { layout: "right to left", rightToLeft: true, next: 41, previous: -41 },
  ])(
    "turns towards the start of the line for the next image, from $layout",
    ({ rightToLeft, next, previous }) => {
      expect(swipeStep(next, rightToLeft)).toBe(1);
      expect(swipeStep(previous, rightToLeft)).toBe(-1);
      // Shorter than the swipe distance: a list's scroll that drifts sideways.
      expect(swipeStep(Math.sign(next) * 39, rightToLeft)).toBe(0);
      expect(swipeStep(Math.sign(previous) * 39, rightToLeft)).toBe(0);
    },
  );

  /** A finger on the set at `x`, as the responder system reports it at time `at`. */
  function touchAt(x: number, at: number, from: { x: number; at: number }) {
    return {
      nativeEvent: { touches: [{ pageX: x, pageY: 0 }] },
      touchHistory: {
        numberActiveTouches: 1,
        indexOfSingleActiveTouch: 0,
        mostRecentTimeStamp: at,
        touchBank: [
          {
            touchActive: true,
            startPageX: from.x,
            startPageY: 0,
            startTimeStamp: from.at,
            currentPageX: x,
            currentPageY: 0,
            currentTimeStamp: at,
            previousPageX: from.x,
            previousPageY: 0,
            previousTimeStamp: from.at,
          },
        ],
      },
    };
  }

  /**
   * Moves a finger across the set from x 200 by `dx`, and lifts it, through
   * the responder events the platform sends the set's view. The testing
   * library sends none to a view that becomes the responder only once a
   * finger moved, so the test hands them over itself.
   */
  async function swipe(dx: number) {
    const area = screen.getByTestId(/-swipe$/);
    const send = (event: string, touch: ReturnType<typeof touchAt>) => {
      const handler: unknown = area.props[event];
      if (typeof handler !== "function") throw new Error(`the set's view has no ${event}`);
      handler(touch);
    };
    const start = { x: 200, at: 1 };
    await act(async () => {
      send("onResponderGrant", touchAt(200, 1, start));
      send("onResponderMove", touchAt(200 + dx, 2, start));
      send("onResponderRelease", touchAt(200 + dx, 3, { x: 200 + dx, at: 2 }));
    });
  }

  it("moves the set to the next image and back as a finger lifts", async () => {
    await renderFeed(memoryApi(world()).api);
    await onScreen(5, 5);
    expect(screen.getByText("Image 1 of 5")).toBeOnTheScreen();
    await swipe(-60);
    expect(screen.getByText("Image 2 of 5")).toBeOnTheScreen();
    await swipe(20);
    expect(screen.getByText("Image 2 of 5")).toBeOnTheScreen();
    await swipe(60);
    expect(screen.getByText("Image 1 of 5")).toBeOnTheScreen();
  });

  it("moves the set the other way in a layout from right to left", async () => {
    const rtl = jest.replaceProperty(I18nManager, "isRTL", true);
    try {
      await renderFeed(memoryApi(world()).api);
      await onScreen(5, 5);
      await swipe(60);
      expect(screen.getByText("Image 2 of 5")).toBeOnTheScreen();
      await swipe(-60);
      expect(screen.getByText("Image 1 of 5")).toBeOnTheScreen();
    } finally {
      rtl.restore();
    }
  });
});

it("stops a download when its post leaves the screen", async () => {
  let signal: AbortSignal | undefined;
  const memory = memoryApi(
    world({
      images: new Map([
        [
          "c0",
          (stop: AbortSignal) => {
            signal = stop;
            return new Promise<ImageRead>(() => {});
          },
        ],
      ]),
    }),
  );
  await renderFeed(memory.api);
  await onScreen(0, 0);
  expect(signal?.aborted).toBe(false);
  await onScreen(4, 5);
  expect(signal?.aborted).toBe(true);
});

it("fetches an image the feed showed not again on the author's page, and stops the feed's downloads there", async () => {
  let signal: AbortSignal | undefined;
  const memory = memoryApi(
    world({
      images: new Map([
        [
          "c2",
          (stop: AbortSignal) => {
            signal = stop;
            return new Promise<ImageRead>(() => {});
          },
        ],
      ]),
    }),
  );
  await renderFeed(memory.api);
  await onScreen(0, 0);
  expect(fetched(memory)).toHaveLength(3);
  const [byline] = screen.getAllByRole("link", { name: /Walker/ });
  if (byline === undefined) throw new Error("no link to the author");
  await fireEvent.press(byline);
  await screen.findByTestId("account-page");
  // The feed is no longer the screen in front: its waiting download stops.
  expect(signal?.aborted).toBe(true);
  await onScreen(0, 0, "account-timeline");
  const c0 = fetched(memory).filter((request) => request.endsWith("/c0"));
  expect(c0).toHaveLength(1);
  expect(drawn("images-p0-1")).toBe("memory:c0");
});

type Rendered = { props: Record<string, unknown>; children: (Rendered | string)[] | null };

/** Every address any view on screen is given to draw. */
function sourcesIn(node: unknown): (string | undefined)[] {
  if (node === null || typeof node !== "object") return [];
  if (Array.isArray(node)) return node.flatMap(sourcesIn);
  const { props, children } = node as Rendered;
  const source = props["source"];
  const own = Array.isArray(source)
    ? source.map((entry: { uri?: string }) => entry.uri)
    : typeof source === "object" && source !== null
      ? [(source as { uri?: string }).uri]
      : [];
  return [...own, ...(children ?? []).flatMap(sourcesIn)];
}

it("sends no request for an image by any road but the image store", async () => {
  const fetchSpy = jest.spyOn(globalThis, "fetch").mockImplementation(async () => {
    throw new Error("no request may leave");
  });
  try {
    const memory = memoryApi(world());
    await renderFeed(memory.api);
    await onScreen(0, 5);
    // Every address an image view draws is the store's, or a placeholder made in the app.
    const addresses = sourcesIn(screen.toJSON());
    expect(addresses.length).toBeGreaterThan(0);
    for (const address of addresses) {
      expect(address?.startsWith("memory:") || address?.startsWith("data:image/bmp;base64,")).toBe(
        true,
      );
    }
    expect(fetchSpy).not.toHaveBeenCalled();
    expect(storesFor(memory.api).images.heldBytes).toBeGreaterThan(0);
  } finally {
    fetchSpy.mockRestore();
  }
});
