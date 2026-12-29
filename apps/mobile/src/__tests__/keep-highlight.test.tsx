// "Keep on your profile": a highlight made of a live story in the viewer or
// of a copy this device keeps, once, whatever answer was lost.

import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import type { Post, Story, StoryContent } from "../session/controller";
import { storesFor } from "../state/accountStores";
import { HighlightKeeper } from "../state/highlights";
import { KeptStoriesScreen } from "../stories/KeptStories";
import { StoriesScreen } from "../stories/StoriesScreen";
import {
  imagePost,
  memoryApi,
  OWN,
  photo,
  profileOf,
  refused,
  videoOf,
} from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

const en = MESSAGES.en;
const NOW = 1_800_000_000;
const HILL = photo("c1", 9 / 16, "A hill.");
const words = { place: "top", text: "Up here." } as const;
const ON_HILL: StoryContent = { kind: "image", image: HILL, words };
const FOG: StoryContent = { kind: "text", text: "Fog." };

const own = (content: StoryContent, more: Partial<Story> = {}): Story => ({
  id: "s1",
  account: OWN,
  content,
  language: "en",
  cameBackAt: null,
  paidPartnership: false,
  mentioned: null,
  publishedAt: NOW - 60,
  expiresAt: NOW - 60 + 86400,
  ...more,
});

const memoryWith = (story: Story) =>
  memoryApi({
    profiles: new Map([[OWN, profileOf(OWN, "quill", "Quill")]]),
    stories: new Map([[OWN, [story]]]),
    time: NOW,
  });
type Memory = ReturnType<typeof memoryApi>;

const viewer = ({ api }: Memory) =>
  renderScreens(api, { index: () => <StoriesScreen api={api} account={OWN} /> }, "/");
const press = async (name: string) => fireEvent.press(await screen.findByRole("button", { name }));
const sure = async (name: string) =>
  fireEvent.press(within(screen.getByTestId("confirm")).getByRole("button", { name }));
const madeOf = ({ world }: Memory) => world.posts.get(OWN) ?? [];
const uploads = ({ requests }: Memory) => requests.filter((one) => one.startsWith("POST /v1/"));

it("makes a post of a live story after a question, without sending the photo again, and says so", async () => {
  const mentioned = "c".repeat(32);
  const memory = memoryWith(own(ON_HILL, { mentioned, paidPartnership: true }));
  await viewer(memory);
  await screen.findByTestId("story-image-bytes");
  await press(en["highlights.keep"]);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    `${en["highlights.keepConfirm"]} The words over the photo then stand below it. ${en["highlights.keepMention"]}`,
  );
  expect(madeOf(memory)).toEqual([]);
  await sure(en["highlights.keep"]);
  expect(await screen.findByTestId("is-highlight")).toHaveTextContent(en["highlights.is"]);
  expect(screen.getByTestId("announcements")).toHaveTextContent(en["highlights.kept"]);
  expect(madeOf(memory)).toMatchObject([
    {
      highlight: true,
      paidPartnership: true,
      parts: [
        { kind: "image", image: { original: "c1", altText: "A hill." } },
        { kind: "text", text: "Up here." },
      ],
    },
  ]);
  expect(uploads(memory)).toEqual([]);
  await press(en["stories.delete"]);
  expect(screen.getByTestId("confirm-question")).toHaveTextContent(
    `${en["stories.deleteConfirm"]} ${en["highlights.staysAfterStory"]}`,
  );
});

it("knows a story that is a highlight already by its photo and text", async () => {
  const memory = memoryWith(own(ON_HILL));
  const other = imagePost("other", OWN, [HILL, "Down there."], NOW);
  const same = imagePost("same", OWN, [HILL, "Up here."], NOW);
  memory.world.posts.set(OWN, [{ ...other, highlight: true }]);
  const { highlights } = storesFor(memory.api);
  await viewer(memory);
  expect(await screen.findByRole("button", { name: en["highlights.keep"] })).toBeOnTheScreen();
  memory.world.posts.set(OWN, [{ ...same, highlight: true }]);
  await act(() => highlights.refresh());
  expect(await screen.findByTestId("is-highlight")).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["highlights.keep"] })).toBeNull();
});

it("goes on with the post it signed when the answer was lost, so there is one", async () => {
  const memory = memoryWith(own(FOG));
  memory.publishSteps({ kind: "stored_then_lost" });
  await viewer(memory);
  await press(en["highlights.keep"]);
  await sure(en["highlights.keep"]);
  expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
  // The row was read before the hub had stored the post.
  memory.queue("readHighlights", { ok: true, value: [] });
  await press(en["common.tryAgain"]);
  expect(await screen.findByTestId("is-highlight")).toBeOnTheScreen();
  expect(madeOf(memory)).toHaveLength(1);
});

it("starts anew once the hub deleted the photo of a post that never arrived", async () => {
  const memory = memoryWith(own(ON_HILL));
  const lost = { kind: "refused", code: "unexpected", signed: true } as const;
  memory.publishSteps(lost, { kind: "abandoned" });
  await viewer(memory);
  await screen.findByTestId("story-image-bytes");
  await press(en["highlights.keep"]);
  await sure(en["highlights.keep"]);
  await press(en["common.tryAgain"]);
  await waitFor(() => expect(memory.calls().runs).toBe(2));
  await press(en["common.tryAgain"]);
  expect(await screen.findByTestId("is-highlight")).toBeOnTheScreen();
  expect(madeOf(memory)).toHaveLength(1);
});

it("says that the profile is full", async () => {
  const memory = memoryWith(own(FOG));
  memory.publishSteps({ kind: "refused", code: "too_many_highlights" });
  await viewer(memory);
  await press(en["highlights.keep"]);
  await sure(en["highlights.keep"]);
  expect(await screen.findByText(en["highlights.full"])).toBeOnTheScreen();
});

describe("a live video story", () => {
  const TIDE: StoryContent = {
    ...{ kind: "video", recording: videoOf("v1", "The tide."), words },
    signed: { manifest: "m1", durationMillis: 5000, width: 1080, height: 1920 },
  };

  it("becomes a post of the same video once the person read what that takes, and sends nothing again", async () => {
    const memory = memoryWith(own(TIDE));
    memory.queue("readVideoSize", { ok: true, value: 9_000_000 });
    await viewer(memory);
    await press(en["highlights.keep"]);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(
      `${en["highlights.keepConfirm"]} ${en["highlights.keepRights"]} The words over the video then stand below it.`,
    );
    await sure(en["highlights.keep"]);
    expect(await screen.findByTestId("is-highlight")).toBeOnTheScreen();
    expect(memory.requests).toContain("GET /media/manifests/m1");
    expect(memory.prepared.at(-1)?.blocks).toMatchObject([
      {
        video: {
          ...{ contentId: "v1", size: 9_000_000, durationMillis: 5000, altText: "The tide." },
          ...{ width: 1080, height: 1920, poster: "poster-v1", posterSize: 4096 },
        },
      },
      { kind: "text", text: "Up here." },
    ]);
    expect(uploads(memory)).toEqual([]);
    // Known again by its video and its words, by whoever opens the viewer next.
    await screen.unmount();
    await viewer(memory);
    expect(await screen.findByTestId("is-highlight")).toBeOnTheScreen();
  });

  it("stays a story when it ended before the person pressed", async () => {
    const memory = memoryWith(own(TIDE));
    memory.queue("readVideoSize", refused({ kind: "highlight", why: "over" }));
    await viewer(memory);
    await press(en["highlights.keep"]);
    await sure(en["highlights.keep"]);
    expect(await screen.findByText(en["highlights.over"])).toBeOnTheScreen();
    expect(madeOf(memory)).toEqual([]);
  });
});

it("waits while the person's own computer checks the photo, then goes on", async () => {
  const memory = memoryWith(own(FOG));
  const { highlights, images, archive } = storesFor(memory.api);
  const waited: number[] = [];
  const after = (ms: number, run: () => void) => {
    waited.push(ms);
    run();
    return () => {};
  };
  const clock = { now: () => NOW * 1000, after };
  const keeper = new HighlightKeeper(memory.api, highlights, images, archive, clock);
  const scan = { kind: "retry", reason: "scan_pending" } as const;
  memory.publishSteps({ ...scan, after: 7 }, { ...scan, after: null });
  expect(await keeper.keepLive(own(FOG))).toEqual({ ok: true, value: null });
  expect(waited).toEqual([7000, 5000]);
  expect(madeOf(memory)).toHaveLength(1);
});

describe("a copy that this device keeps", () => {
  /** The first bytes of a PNG of 9 by 16. */
  const png = Uint8Array.from([
    ...[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 13, 0x49, 0x48, 0x44, 0x52],
    ...[0, 0, 0, 9, 0, 0, 0, 16, 8, 6, 0, 0, 0, 0, 0, 0, 0],
  ]);
  async function page(bytes: Uint8Array, posts: Post[] = []) {
    const memory = memoryApi({ posts: new Map([[OWN, posts]]) });
    const { archive } = storesFor(memory.api);
    await archive.turn(true);
    const described = { size: bytes.length, mediaType: "image/png", altText: "A hill.", words };
    const story = { id: "s1", at: NOW, language: "en", paidPartnership: false, text: "" };
    await archive.keep({ ...story, photo: described }, async () => bytes);
    const index = () => <KeptStoriesScreen api={memory.api} />;
    await renderScreens(memory.api, { index }, "/");
    await press(en["highlights.keep"]);
    await sure(en["highlights.keep"]);
    return memory;
  }

  it("becomes a post with its photo sent again", async () => {
    const memory = await page(png);
    expect(await screen.findByTestId("is-highlight")).toBeOnTheScreen();
    expect(madeOf(memory)).toMatchObject([
      { highlight: true, parts: [{ kind: "image" }, { kind: "text", text: "Up here." }] },
    ]);
    await waitFor(() => expect(uploads(memory)).toHaveLength(1));
  });

  it("becomes a post with its video and its picture sent again, after a question that says so", async () => {
    const memory = memoryApi();
    const { archive } = storesFor(memory.api);
    await archive.turn(true);
    const photo = { size: png.length, mediaType: "image/png", altText: "The tide.", words };
    const video = { contentId: "f1", size: 4, durationMillis: 5000, width: 9, height: 16 };
    const story = { id: "s1", at: NOW, language: "en", paidPartnership: false, text: "" };
    const film = Uint8Array.of(1, 2, 3, 4);
    await archive.keep({ ...story, photo, video }, async (part) => (part === "video" ? film : png));
    const index = () => <KeptStoriesScreen api={memory.api} />;
    await renderScreens(memory.api, { index }, "/");
    await press(en["highlights.keep"]);
    expect(screen.getByTestId("confirm-question")).toHaveTextContent(
      new RegExp(`${en["highlights.keepRights"]} ${en["highlights.keepSends"]}`),
    );
    await sure(en["highlights.keep"]);
    expect(await screen.findByTestId("is-highlight")).toBeOnTheScreen();
    expect(memory.uploaded).toEqual([
      { contentId: "f1", bytes: film },
      { contentId: `content-${png.length}`, bytes: png },
    ]);
    expect(madeOf(memory)).toMatchObject([
      { highlight: true, parts: [{ recording: { original: "f1" } }, { text: "Up here." }] },
    ]);
  });

  it("makes no second highlight of a story that is one", async () => {
    const same = photo(`content-${png.length}`, 9 / 16, "A hill.");
    const there = { ...imagePost("there", OWN, [same, "Up here."], NOW), highlight: true } as const;
    const memory = await page(png, [there]);
    expect(await screen.findByTestId("is-highlight")).toBeOnTheScreen();
    expect(madeOf(memory)).toEqual([there]);
    expect(uploads(memory)).toEqual([]);
  });

  it("stays a copy when its photo cannot be read", async () => {
    const memory = await page(Uint8Array.of(1, 2, 3));
    expect(await screen.findByText(en["highlights.noPhoto"])).toBeOnTheScreen();
    expect(madeOf(memory)).toEqual([]);
  });
});
