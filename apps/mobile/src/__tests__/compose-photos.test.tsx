// The create tab with photos: picking, the copy shown as the post will show
// it, the alt text right after each photo, the frame, moving and removing,
// the files it refuses, and the refusals that name a photo.

import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, waitFor, within } from "expo-router/testing-library";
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

async function setup(look: Look = {}) {
  const photos = memoryPhotos();
  const memory = memoryApi({}, { photos: photos.kit });
  rendered.push(memory.api);
  await renderScreens(memory.api, { index: () => <ComposeScreen api={memory.api} /> }, "/", look);
  return { memory, photos };
}

const picked = (name: string, seed: number, width = 40, height = 30) => ({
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
  await pick(photos, picked("hill.png", 1), picked("lake.png", 2, 30, 40));
  expect(screen.getByLabelText("Photo 1 of 2, no description yet")).toBeOnTheScreen();
  expect(screen.getByLabelText("Photo 2 of 2, no description yet")).toBeOnTheScreen();
  expect(screen.getByText(/2 photos have no description yet/)).toBeOnTheScreen();
  expect(memory.requests).toEqual([]);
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
  expect(within(first).queryByRole("button", { name: en["compose.photo.earlier"] })).toBeNull();
  expect(within(second).queryByRole("button", { name: en["compose.photo.later"] })).toBeNull();
  await fireEvent.changeText(
    within(first).getByLabelText("Description of Photo 1 of 2"),
    "First picked.",
  );
  await fireEvent.press(within(first).getByRole("button", { name: en["compose.photo.later"] }));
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

it("removes a photo and frees its copy", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2));
  await fireEvent.press(
    within(screen.getByTestId("compose-photo-1")).getByRole("button", {
      name: en["compose.photo.remove"],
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
  await pick(photos, picked("a.png", 1, 40, 30));
  await fireEvent.press(button(en["compose.photo.frame"]));
  const frames = screen.getByTestId("compose-frames-1");
  expect(within(frames).getByRole("button", { name: "4:3, chosen" })).toBeOnTheScreen();
  await fireEvent.press(within(frames).getByRole("button", { name: "1:1" }));
  await waitFor(() => expect(photos.made).toEqual(["memory-copy:1", "memory-copy:2"]));
  expect(photos.revoked).toEqual(["memory-copy:1"]);
  await fireEvent.press(post());
  expect(await screen.findByText("profile screen")).toBeOnTheScreen();
  expect(memory.prepared[0]?.blocks[0]).toMatchObject({
    kind: "image",
    image: { aspectRatio: 1, width: 30, height: 30 },
  });
});

it("names each file it refuses, and why", async () => {
  const { photos } = await setup();
  await pick(
    photos,
    picked("hill.png", 1),
    { name: "notes.txt", blob: new Blob(["A list"]) },
    { name: "loop.gif", blob: new Blob(["GIF89a......"]) },
    { name: "drawing.svg", blob: new Blob(["<svg/>"]) },
    { name: "phone.heic", blob: new Blob([Uint8Array.of(0, 0, 0, 24), "ftypheic"]) },
    picked("hill again.png", 1),
  );
  const refused = screen.getByTestId("compose-refused");
  expect(within(refused).getByText("notes.txt is not a photo the app can read.")).toBeOnTheScreen();
  expect(
    within(refused).getByText(
      "loop.gif is in the GIF format. The app takes JPEG, PNG and WebP photos.",
    ),
  ).toBeOnTheScreen();
  expect(
    within(refused).getByText(
      "drawing.svg is in the SVG format. The app takes JPEG, PNG and WebP photos.",
    ),
  ).toBeOnTheScreen();
  expect(
    within(refused).getByText(
      "phone.heic is in the HEIC format. The app takes JPEG, PNG and WebP photos.",
    ),
  ).toBeOnTheScreen();
  expect(within(refused).getByText("hill again.png is already in this post.")).toBeOnTheScreen();
  expect(screen.getByLabelText("Photo 1 of 1, no description yet")).toBeOnTheScreen();
  // The next pick starts a new list.
  await pick(photos, picked("lake.png", 2));
  expect(screen.queryByTestId("compose-refused")).toBeNull();
});

it("says how many it left out past the limit", async () => {
  const { photos } = await setup();
  await pick(photos, ...Array.from({ length: 33 }, (_, i) => picked(`${i}.png`, i + 1, 8, 8)));
  expect(
    screen.getByText("2 photos were left out: a post holds up to 31 photos."),
  ).toBeOnTheScreen();
  expect(add()).toBeDisabled();
});

it("shows a refusal of a photo at that photo", async () => {
  const { memory, photos } = await setup();
  await pick(photos, picked("a.png", 1), picked("b.png", 2));
  memory.publishSteps({ kind: "refused", code: "image_location_metadata", block: 1, at: "upload" });
  await fireEvent.press(post());
  const second = screen.getByTestId("compose-photo-2");
  expect(await within(second).findByText(en["compose.photo.fault.metadata"])).toBeOnTheScreen();
  expect(
    within(screen.getByTestId("compose-photo-1")).queryByText(en["compose.photo.fault.metadata"]),
  ).toBeNull();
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
  expect(screen.getByRole("button", { name: de["compose.photo.remove"] })).toBeOnTheScreen();
});
