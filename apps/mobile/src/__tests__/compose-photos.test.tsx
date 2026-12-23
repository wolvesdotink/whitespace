// The create tab with photos: picking, the copy shown as the post will show
// it, the alt text right after each photo, the frame, moving and removing,
// the files it refuses, and the refusals that name a photo.

import { png, pngClaiming } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
import { AccessibilityInfo } from "react-native";
import { ComposeScreen } from "../compose/ComposeScreen";
import type { AccountApi } from "../session/controller";
import { endStores } from "../state/accountStores";
import { memoryApi, OWN } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { type Look, renderScreens } from "../testing/screens";

jest.mock("expo-localization", () => ({
  ...jest.requireActual("expo-localization"),
  useLocales: () => [{ languageTag: "en-US" }],
}));

const en = MESSAGES.en;
const de = MESSAGES.de;

const rendered: AccountApi[] = [];
afterEach(() => {
  for (const api of rendered.splice(0)) endStores(api);
});

async function setup(look: Look = {}, photos = memoryPhotos(), kit = photos.kit) {
  const memory = memoryApi({}, { photos: kit });
  rendered.push(memory.api);
  await renderScreens(memory.api, { index: () => <ComposeScreen api={memory.api} /> }, "/", look);
  return { memory, photos };
}

const picked = (name: string, seed: number, width = 160, height = 120) => ({
  name,
  blob: new Blob([png(width, height, seed)]),
});
const button = (name: string) => screen.getByRole("button", { name });
const add = () => screen.getByTestId("compose-add-photos");
const post = () => button(en["compose.post"]);

async function pick(
  photos: ReturnType<typeof memoryPhotos>,
  ...files: ReturnType<typeof picked>[]
) {
  photos.pick(...files);
  await fireEvent.press(add());
  await waitFor(() => expect(screen.queryByText(en["compose.photo.making"])).toBeNull());
}

it("shows each picked photo as the post will, and sends nothing before Post", async () => {
  const { memory, photos } = await setup();
  expect(screen.getByText(en["compose.photosPrivacy"].replace("{max}", "31"))).toBeOnTheScreen();
  await pick(photos, picked("hill.png", 1), picked("lake.png", 2, 120, 160));
  expect(screen.getByLabelText("Photo 1 of 2, no description yet")).toBeOnTheScreen();
  expect(screen.getByLabelText("Photo 2 of 2, no description yet")).toBeOnTheScreen();
  expect(screen.getByText(/2 photos have no description yet/)).toBeOnTheScreen();
  expect(memory.requests).toEqual(["GET /moderation/statements"]);
  expect(memory.uploaded).toEqual([]);
  expect(memory.calls()).toEqual({ runs: 0, abandons: 0 });
  // A post of photos alone is a post.
  expect(post()).toBeEnabled();
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.uploaded).toHaveLength(2);
});

it("puts each photo's description right after it, and names the photo by it", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("hill.png", 1), picked("lake.png", 2));
  const first = screen.getByTestId("compose-photo-1");
  const field = within(first).getByLabelText("Description of Photo 1 of 2");
  await fireEvent.changeText(field, "A green hill under a pale sky.");
  expect(
    within(first).getByLabelText("Photo 1 of 2: A green hill under a pale sky."),
  ).toBeOnTheScreen();
  expect(screen.getByText(/One photo has no description yet/)).toBeOnTheScreen();
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.world.posts.get(OWN)?.[0]).toMatchObject({
    parts: [
      { kind: "image", image: { altText: "A green hill under a pale sky." } },
      { kind: "image", image: { altText: "" } },
    ],
  });
});

it("takes a description of 1500 characters, and says how much one is too long and keeps Post off", async () => {
  const { photos } = await setup();
  await pick(photos, picked("hill.png", 1));
  const field = screen.getByLabelText("Description of Photo 1 of 1");
  // Posts protocol section 9.5: at most 1500 grapheme clusters.
  await fireEvent.changeText(field, "a".repeat(1500));
  expect(screen.queryByText(/too many/)).not.toBeOnTheScreen();
  expect(post()).toBeEnabled();
  await fireEvent.changeText(field, "a".repeat(1501));
  expect(screen.getByText("1 character too many. Make the description shorter.")).toBeOnTheScreen();
  expect(post()).toBeDisabled();
});

it("moves a photo earlier and later, and offers no move past either end", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2));
  const first = screen.getByTestId("compose-photo-1");
  const second = screen.getByTestId("compose-photo-2");
  expect(within(first).queryByRole("button", { name: "Move earlier, photo 1" })).toBeNull();
  expect(within(second).queryByRole("button", { name: "Move later, photo 2" })).toBeNull();
  await fireEvent.changeText(
    within(first).getByLabelText("Description of Photo 1 of 2"),
    "First picked.",
  );
  await fireEvent.press(within(first).getByRole("button", { name: "Move later, photo 1" }));
  expect(
    within(screen.getByTestId("compose-photo-2")).getByLabelText("Description of Photo 2 of 2"),
  ).toHaveDisplayValue("First picked.");
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.world.posts.get(OWN)?.[0]).toMatchObject({
    parts: [
      { kind: "image", image: { altText: "" } },
      { kind: "image", image: { altText: "First picked." } },
    ],
  });
});

it("names each photo's buttons by its place, with the words they show", async () => {
  const { photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2), picked("c.png", 3));
  const second = screen.getByTestId("compose-photo-2");
  for (const [label, name] of [
    [en["compose.photo.frame"], "Frame of photo 2"],
    [en["compose.photo.earlier"], "Move earlier, photo 2"],
    [en["compose.photo.later"], "Move later, photo 2"],
    [en["compose.photo.remove"], "Remove photo 2"],
  ] as const) {
    const found = within(second).getByRole("button", { name });
    expect(found).toHaveTextContent(label);
    expect(name.toLowerCase()).toContain(label.toLowerCase());
  }
});

it("removes a photo and frees its copy", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2));
  await fireEvent.press(
    within(screen.getByTestId("compose-photo-1")).getByRole("button", {
      name: "Remove photo 1",
    }),
  );
  expect(screen.getByLabelText("Photo 1 of 1, no description yet")).toBeOnTheScreen();
  expect(photos.revoked).toEqual(["memory-copy:1"]);
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.uploaded).toHaveLength(1);
});

it("changes a photo's frame and shows the new copy", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1, 160, 120));
  await fireEvent.press(button("Frame of photo 1"));
  const frames = screen.getByTestId("compose-frames-1");
  // The chosen frame says so as its state, not in its name.
  expect(within(frames).getByRole("button", { name: "4:3" })).toBeSelected();
  expect(within(frames).getByRole("button", { name: "1:1" })).not.toBeSelected();
  await fireEvent.press(within(frames).getByRole("button", { name: "1:1" }));
  await waitFor(() => expect(photos.made).toEqual(["memory-copy:1", "memory-copy:2"]));
  expect(photos.revoked).toEqual(["memory-copy:1"]);
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.prepared[0]?.blocks[0]).toMatchObject({
    kind: "image",
    image: { aspectRatio: 1, width: 120, height: 120 },
  });
});

it("names each file it refuses, and why, with what to do instead", async () => {
  const { photos } = await setup();
  await pick(
    photos,
    picked("hill.png", 1),
    { name: "notes.txt", blob: new Blob(["A list"]) },
    { name: "loop.gif", blob: new Blob(["GIF89a......"]) },
    { name: "drawing.svg", blob: new Blob(["<svg/>"]) },
    { name: "phone.heic", blob: new Blob([Uint8Array.of(0, 0, 0, 24), "ftypheic"]) },
    { name: "huge.png", blob: new Blob([pngClaiming(30_000, 30_000)]) },
    { name: "huge.jpg", blob: new Blob([png(4, 4, 3), new ArrayBuffer(64 * 2 ** 20)]) },
    picked("strip.png", 4, 20, 300),
    picked("hill again.png", 1),
  );
  const refused = screen.getByTestId("compose-refused");
  for (const sentence of [
    "notes.txt is not a photo the app can read. Choose a JPEG, PNG or WebP photo.",
    "loop.gif is a GIF file. The app takes JPEG, PNG and WebP photos. Save it as JPEG and add it again.",
    "drawing.svg is an SVG file. The app takes JPEG, PNG and WebP photos. Save it as JPEG and add it again.",
    "phone.heic is a HEIC file. The app takes JPEG, PNG and WebP photos. Save it as JPEG and add it again.",
    "huge.png has more pixels than Whitespace takes. Choose a smaller version of the photo.",
    "huge.jpg is larger than 64 MB. Choose a smaller version of the photo.",
    "strip.png is too small in one direction: its copy would be less than 64 pixels wide or tall. Choose a larger photo.",
    "hill again.png is already in this post.",
  ]) {
    expect(refused).toHaveTextContent(sentence, { exact: false });
  }
  expect(screen.getByLabelText("Photo 1 of 1, no description yet")).toBeOnTheScreen();
  // The next pick starts a new list.
  await pick(photos, picked("lake.png", 2));
  expect(screen.queryByTestId("compose-refused")).toBeNull();
});

it("lists refused files in one alert, at the size of the help text, each file apart", async () => {
  const { photos } = await setup();
  await pick(
    photos,
    { name: "notes.txt", blob: new Blob(["A list"]) },
    { name: "loop.gif", blob: new Blob(["GIF89a......"]) },
  );
  const refused = screen.getByTestId("compose-refused");
  const alerts = within(refused).getAllByRole("alert");
  expect(alerts).toHaveLength(1);
  expect(alerts[0]).toHaveStyle({ fontSize: 13 });
  // An empty line between the files, not one run of sentences.
  expect(alerts[0]?.props["children"]).toBe(
    [
      "notes.txt is not a photo the app can read. Choose a JPEG, PNG or WebP photo.",
      "loop.gif is a GIF file. The app takes JPEG, PNG and WebP photos. Save it as JPEG and add it again.",
    ].join("\n\n"),
  );
});

it("says why Post is off, in words beside it", async () => {
  // The copy is ready when the test says.
  const photos = memoryPhotos();
  let finish = () => {};
  const held = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const memory = memoryApi(
    {},
    {
      photos: {
        pick: photos.kit.pick,
        prepare: async (source, aspect) => {
          await held;
          return photos.kit.prepare(source, aspect);
        },
      },
    },
  );
  rendered.push(memory.api);
  await renderScreens(memory.api, { index: () => <ComposeScreen api={memory.api} /> });
  const blocked = () => screen.getByTestId("compose-blocked");
  expect(post()).toBeDisabled();
  expect(blocked()).toHaveTextContent(en["compose.blocked.empty"]);
  photos.pick(picked("hill.png", 1));
  await fireEvent.press(add());
  expect(await screen.findByText(en["compose.blocked.making"])).toBeOnTheScreen();
  expect(post()).toBeDisabled();
  finish();
  await waitFor(() => expect(screen.queryByTestId("compose-blocked")).toBeNull());
  expect(post()).toBeEnabled();
  await fireEvent.changeText(
    screen.getByLabelText("Description of Photo 1 of 1"),
    "a".repeat(1501),
  );
  expect(blocked()).toHaveTextContent(en["compose.blocked.over"]);
});

it("says how many it left out past the limit", async () => {
  const { photos } = await setup();
  await pick(photos, ...Array.from({ length: 33 }, (_, i) => picked(`${i}.png`, i + 1, 64, 64)));
  expect(
    screen.getByText("2 photos were left out: a post holds up to 31 photos."),
  ).toBeOnTheScreen();
  expect(add()).toBeDisabled();
});

it("keeps Add photos on while the chooser is open or the copies are made, and opens no second chooser meanwhile", async () => {
  // The encoder holds every copy until `copied` is called.
  const photos = memoryPhotos();
  let copied = () => {};
  const held = new Promise<void>((resolve) => {
    copied = resolve;
  });
  await setup({}, photos, {
    ...photos.kit,
    prepare: async (source, aspect) => {
      await held;
      return photos.kit.prepare(source, aspect);
    },
  });
  const answer = photos.holdPick();
  photos.pick(picked("b.png", 2));
  await fireEvent.press(add());
  expect(add()).toBeEnabled();
  await fireEvent.press(add());
  answer(picked("a.png", 1));
  expect(await screen.findByLabelText("Photo 1 of 1, no description yet")).toBeOnTheScreen();
  // The chooser answered, and the copy is still being made.
  expect(screen.getByText(en["compose.photo.making"])).toBeOnTheScreen();
  expect(add()).toBeEnabled();
  await fireEvent.press(add());
  copied();
  await waitFor(() => expect(screen.queryByText(en["compose.photo.making"])).toBeNull());
  // The next press opens a chooser again: it answers with b.png, which the
  // ignored presses left for it.
  await pick(photos, picked("c.png", 3));
  expect(screen.getByLabelText("Photo 2 of 2, no description yet")).toBeOnTheScreen();
  expect(screen.queryAllByLabelText(/^Photo \d of 3/)).toEqual([]);
});

it("says a refusal of a photo above Post, naming the photo, and reads it out", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2));
  memory.publishSteps({ kind: "refused", code: "image_location_metadata", block: 1, at: "upload" });
  await fireEvent.press(post());
  const said = `Photo 2 of 2: ${en["compose.photo.fault.metadata"]}`;
  expect(await within(screen.getByTestId("compose-status")).findByText(said)).toBeOnTheScreen();
  expect(AccessibilityInfo.announceForAccessibility).toHaveBeenLastCalledWith(said);
});

it("shows a refusal of a description at its field", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2));
  memory.publishSteps({ kind: "refused", code: "invalid_characters", block: 1 });
  await fireEvent.press(post());
  const second = screen.getByTestId("compose-photo-2");
  expect(await within(second).findByText(en["compose.error.characters"])).toBeOnTheScreen();
});

it("lets the person stop a post that waits before anything is signed", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2));
  memory.publishSteps({ kind: "retry", reason: "network", after: null });
  await fireEvent.press(post());
  expect(await screen.findByText(en["compose.wait.network"])).toBeOnTheScreen();
  // Stopped before anything was signed: the person may stop and edit.
  await fireEvent.press(button(en["compose.stop"]));
  expect(add()).toBeEnabled();
});

it("shows which photo it uploads, in a line a screen reader is not interrupted by", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2));
  // The provider takes the first upload and does not answer yet.
  memory.publishSteps({ kind: "hang", at: "upload" });
  await fireEvent.press(post());
  const progress = await screen.findByTestId("compose-progress");
  expect(progress).toHaveTextContent("Uploading photo 1 of 2…");
  // Not a live region: the store says once that the post is on its way.
  expect(progress.props["aria-live"]).toBeUndefined();
  expect(progress.props["accessibilityLiveRegion"]).toBeUndefined();
  await fireEvent.press(button(en["compose.stop"]));
  expect(add()).toBeEnabled();
});

it("counts no photo past the last once every upload is held", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2));
  // The core reports "uploading, 2 of 2 held" after the last upload.
  memory.publishSteps({ kind: "hang", at: "uploaded" });
  await fireEvent.press(post());
  expect(await screen.findByTestId("compose-progress")).toHaveTextContent(
    "Uploading photo 2 of 2…",
  );
  await fireEvent.press(button(en["compose.stop"]));
  expect(add()).toBeEnabled();
});

it("offers no photos where the platform has no picker", async () => {
  const memory = memoryApi();
  rendered.push(memory.api);
  await renderScreens(memory.api, { index: () => <ComposeScreen api={memory.api} /> });
  expect(screen.queryByTestId("compose-add-photos")).toBeNull();
  expect(screen.queryByText(/Before anything is uploaded/)).toBeNull();
});

it("speaks German", async () => {
  const { photos } = await setup({ locale: "de" });
  photos.pick(picked("hill.png", 1));
  await fireEvent.press(screen.getByRole("button", { name: de["compose.addPhotos"] }));
  expect(await screen.findByLabelText("Foto 1 von 1, noch ohne Beschreibung")).toBeOnTheScreen();
  expect(screen.getByLabelText("Beschreibung von Foto 1 von 1")).toBeOnTheScreen();
  expect(screen.getByRole("button", { name: "Entfernen, Foto 1" })).toBeOnTheScreen();
});
