// The camera beside the choice of files, in the composer and the story
// writer: why it asks before the platform does, nothing taken before the
// press, a refusal that leaves the files, a camera that is off once nobody
// looks at it, and on a phone the photo of a run that the system ended.
// A real camera stream is in the browser spec `camera`.

import { png } from "@whitespace/crypto/test-png";
import { MESSAGES } from "@whitespace/i18n";
import * as picker from "expo-image-picker";
import { router, Stack } from "expo-router";
import { act, fireEvent, screen, waitFor } from "expo-router/testing-library";
import { AppState } from "react-native";
import { ComposeScreen } from "../compose/ComposeScreen";
import type { Camera, Shot, Viewfinder } from "../photos/camera";
import { nativeCamera } from "../photos/nativePhotos";
import type { PhotoPrep } from "../photos/prepare";
import type { PickedRecording, RecordingKit } from "../recordings/prepare";
import type { AccountApi } from "../session/controller";
import { endStores, storesFor } from "../state/accountStores";
import { STORY_ASPECT } from "../stories/localPicture";
import { storedFlag } from "../stories/publishedHere";
import { StoryWriter } from "../stories/StoryWriter";
import { deferred, memoryApi } from "../testing/memoryApi";
import { memoryPhotos } from "../testing/memoryPhotos";
import { renderScreens } from "../testing/screens";

jest.mock("expo-image-picker", () => ({
  ...jest.requireActual("expo-image-picker"),
  getCameraPermissionsAsync: jest.fn(),
  requestCameraPermissionsAsync: jest.fn(),
  launchCameraAsync: jest.fn(),
  getPendingResultAsync: jest.fn(),
}));
const phone = jest.mocked(picker);

const en = MESSAGES.en;
const rendered: AccountApi[] = [];
afterEach(() => {
  jest.restoreAllMocks();
  for (const api of rendered.splice(0)) endStores(api);
});

const PHOTO = { name: "camera.jpg", blob: new Blob([png(160, 120, 1)]) };

/** A camera that answers `shot`, and says what was asked of it. */
function fakeCamera(shot: Shot, asks = true) {
  const opened: (string | null)[] = [];
  const camera: Camera = {
    isSystem: false,
    asks: async () => asks,
    open: async (use) => {
      opened.push(use);
      return shot;
    },
    left: async () => null,
  };
  return { camera, opened };
}

function fakeFinder() {
  const stop = jest.fn();
  const shoot = jest.fn(async () => PHOTO);
  let end = () => {};
  const finder: Viewfinder = {
    show: () => {},
    shoot,
    other: null,
    onEnd: (listener) => {
      end = listener;
    },
    stop,
  };
  return { shot: { kind: "viewfinder", finder } as const, stop, shoot, end: () => end() };
}

async function setup(camera: Camera, where: "post" | "story" = "post", recordings?: RecordingKit) {
  const photos = memoryPhotos();
  const memory = memoryApi(
    {},
    { photos: { ...photos.kit, camera }, ...(recordings && { recordings }) },
  );
  rendered.push(memory.api);
  await renderScreens(memory.api, {
    _layout: () => <Stack screenOptions={{ headerShown: false }} />,
    index: () =>
      where === "post" ? (
        <ComposeScreen api={memory.api} />
      ) : (
        <StoryWriter api={memory.api} published={storedFlag(undefined)} />
      ),
  });
  return { memory, photos };
}

const button = (name: string) => screen.getByRole("button", { name });
const press = (name: string) => fireEvent.press(button(name));
const taken = () => screen.findByLabelText("Photo 1 of 1, no description yet");

it.each([
  ["post", en["compose.addPhotos"]],
  ["story", en["storyWriter.addPhoto"]],
] as const)(
  "says in a %s why it asks, before the browser does, and a refusal leaves the choice of files",
  async (where, files) => {
    const { camera, opened } = fakeCamera({ kind: "refused" });
    await setup(camera, where);
    await press(en["camera.take"]);
    expect(await screen.findByText(en["camera.whyBrowser"])).toBeOnTheScreen();
    expect(opened).toEqual([]);
    await press(en["camera.open"]);
    expect(await screen.findByText(en["camera.refusedBrowser"])).toBeOnTheScreen();
    expect(opened).toEqual([where]);
    expect(button(files)).toBeEnabled();
  },
);

it("takes nothing before the press, and the photo then goes the way of a chosen file, with the camera off", async () => {
  const view = fakeFinder();
  const { memory, photos } = await setup(fakeCamera(view.shot, false).camera);
  await press(en["camera.take"]);
  await screen.findByTestId("viewfinder");
  expect(view.shoot).not.toHaveBeenCalled();
  await press(en["camera.shoot"]);
  expect(await taken()).toBeOnTheScreen();
  expect(view.stop).toHaveBeenCalled();
  expect(screen.queryByTestId("camera")).toBeNull();
  // The app's own copy, and not what the camera gave.
  expect(photos.written).toHaveLength(1);
  expect(memory.uploaded).toEqual([]);
});

it("keeps a photo that the person takes while the choice of files is still open", async () => {
  const { photos } = await setup(fakeCamera({ kind: "taken", taken: PHOTO }, false).camera);
  photos.holdPick();
  await press(en["compose.addPhotos"]);
  await press(en["camera.take"]);
  expect(await taken()).toBeOnTheScreen();
});

it.each([
  ["while the copy of a chosen file is still made", true],
  ["after a chosen file came into the story", false],
])("puts the photo that the person takes %s into the story", async (_, making) => {
  let start = (_: Shot) => {};
  const starting = new Promise<Shot>((resolve) => {
    start = resolve;
  });
  const camera = { ...fakeCamera({ kind: "none" }, false).camera, open: () => starting };
  const { memory, photos } = await setup(camera, "story");
  const file = photos.holdPick();
  const { storyDraft } = storesFor(memory.api);
  const [copy, later] = [deferred<PhotoPrep>(), deferred<PhotoPrep>()];
  const made = memory.api.photos?.prepare;
  if (memory.api.photos === undefined || made === undefined) throw new Error("no photos");
  const prepare = jest.spyOn(memory.api.photos, "prepare");
  prepare.mockReturnValueOnce(copy.promise).mockReturnValueOnce(later.promise);
  const chosen = { name: "chosen.png", blob: new Blob([png(90, 160, 2)]) };
  const first = made(chosen.blob, STORY_ASPECT);
  const taken = await made(PHOTO.blob, STORY_ASPECT);
  if (!taken.ok) throw new Error("no copy");
  await press(en["storyWriter.addPhoto"]);
  await press(en["camera.take"]);
  await act(async () => file(chosen));
  if (!making) await act(async () => copy.resolve(await first));
  await act(async () => start({ kind: "taken", taken: PHOTO }));
  if (making) await act(async () => copy.resolve(await first));
  expect(prepare.mock.calls.map(([blob]) => blob)).toEqual([chosen.blob, PHOTO.blob]);
  await act(async () => later.resolve(taken));
  expect(storyDraft.getSnapshot()).toMatchObject({ kind: "photo", photo: taken.photo });
});

it("lets the person cancel while the camera starts, and turns off one that starts after that", async () => {
  const view = fakeFinder();
  let start = (_: Shot) => {};
  const starting = new Promise<Shot>((resolve) => {
    start = resolve;
  });
  await setup({ ...fakeCamera(view.shot, false).camera, open: () => starting });
  await press(en["camera.take"]);
  await screen.findByText(en["camera.starting"]);
  await press(en["common.cancel"]);
  expect(screen.queryByTestId("camera")).toBeNull();
  await act(async () => start(view.shot));
  expect(view.stop).toHaveBeenCalled();
  expect(screen.queryByTestId("camera")).toBeNull();
});

it.each([
  ["the person closes it", () => press(en["camera.close"])],
  ["another screen shows", () => act(() => router.push("/profile"))],
])("turns the camera off once %s", async (_, away) => {
  const view = fakeFinder();
  await setup(fakeCamera(view.shot, false).camera);
  await press(en["camera.take"]);
  await screen.findByTestId("viewfinder");
  expect(view.stop).not.toHaveBeenCalled();
  await away();
  await waitFor(() => expect(view.stop).toHaveBeenCalled());
});

it("turns the camera off once the app is in the background, and says so when it goes away by itself", async () => {
  const listen = jest.spyOn(AppState, "addEventListener");
  const view = fakeFinder();
  await setup(fakeCamera(view.shot, false).camera);
  await press(en["camera.take"]);
  await screen.findByTestId("viewfinder");
  await act(async () => {
    for (const [type, listener] of listen.mock.calls) if (type === "change") listener("background");
  });
  expect(view.stop).toHaveBeenCalledTimes(1);
  await act(async () => {
    for (const [type, listener] of listen.mock.calls) if (type === "change") listener("active");
  });
  await press(en["camera.take"]);
  await screen.findByTestId("viewfinder");
  await act(async () => view.end());
  expect(screen.getByText(en["camera.none"])).toBeOnTheScreen();
});

it.each(["post", "story"] as const)(
  "says why before the phone's camera takes a video into a %s, and a refusal leaves the choice of files",
  async (where) => {
    const video = { name: "film.mov", blob: new Blob(["film"]) };
    const copy = jest.fn<Promise<null>, Parameters<RecordingKit["copy"]>>(async () => null);
    const kit = { stories: true, pick: async () => null, copy, poster: async () => null };
    const filming = deferred<Shot<PickedRecording>>();
    const open = jest
      .fn<Promise<Shot<PickedRecording>>, []>()
      .mockResolvedValueOnce({ kind: "refused" })
      .mockReturnValue(filming.promise);
    const film = { isSystem: true, asks: async () => true, open, left: async () => null };
    await setup(fakeCamera({ kind: "none" }).camera, where, { ...kit, film });
    await press(en["compose.recording.film"]);
    expect(await screen.findByText(en["camera.whyFilm"])).toBeOnTheScreen();
    expect(open).not.toHaveBeenCalled();
    await press(en["camera.open"]);
    expect(await screen.findByText(en["camera.refusedFilm"])).toBeOnTheScreen();
    expect(
      button(en[where === "post" ? "compose.recording.add" : "storyWriter.addVideo"]),
    ).toBeEnabled();
    await press(en["compose.recording.film"]);
    await press(en["camera.open"]);
    // The phone's camera or file dialog says for itself that it opens.
    expect(screen.queryByText(en["camera.starting"])).toBeNull();
    await act(async () => filming.resolve({ kind: "taken", taken: video }));
    await waitFor(() => expect(copy).toHaveBeenCalled());
    expect(copy.mock.calls[0]?.slice(0, 2)).toEqual([video.blob, where]);
  },
);

describe("a phone's own camera", () => {
  const asset = { uri: "file:///cache/ImagePicker/1.jpg", width: 4000, height: 3000 };
  const picture = { canceled: false as const, assets: [asset] };
  const permission = (granted: boolean) =>
    ({ granted, status: "x", expires: "never", canAskAgain: true }) as unknown as Awaited<
      ReturnType<typeof picker.getCameraPermissionsAsync>
    >;

  function memoryValues() {
    const held = new Map<string, string>();
    return {
      getItem: (key: string) => held.get(key) ?? null,
      setItem: (key: string, value: string) => void held.set(key, value),
      removeItem: (key: string) => void held.delete(key),
    };
  }

  it("does not open without the permission, and gives the photo with it", async () => {
    const { camera, mayHoldPhoto } = nativeCamera(memoryValues());
    expect(mayHoldPhoto).toBe(false);
    phone.requestCameraPermissionsAsync.mockResolvedValueOnce(permission(false));
    expect(await camera.open("post")).toEqual({ kind: "refused" });
    expect(phone.launchCameraAsync).not.toHaveBeenCalled();
    phone.requestCameraPermissionsAsync.mockResolvedValue(permission(true));
    phone.launchCameraAsync.mockResolvedValueOnce(picture);
    expect(await camera.open("post")).toMatchObject({ kind: "taken" });
    phone.launchCameraAsync.mockResolvedValueOnce({ canceled: true, assets: null });
    expect(await camera.open("post")).toEqual({ kind: "closed" });
    phone.launchCameraAsync.mockRejectedValueOnce(new Error("no camera"));
    expect(await camera.open("post")).toEqual({ kind: "none" });
  });

  it("gives the photo of a run that the system ended to the writer that asked for it, once", async () => {
    const values = memoryValues();
    phone.requestCameraPermissionsAsync.mockResolvedValue(permission(true));
    // The app ends while the camera is open: no answer comes.
    phone.launchCameraAsync.mockReturnValueOnce(new Promise(() => undefined));
    void nativeCamera(values).camera.open("story");
    await act(async () => {});
    const next = nativeCamera(values);
    expect(next.mayHoldPhoto).toBe(true);
    phone.getPendingResultAsync.mockResolvedValue(picture);
    expect(await next.camera.left("post")).toBeNull();
    expect(await next.camera.left("story")).toMatchObject({ name: "camera.jpg" });
    expect(await next.camera.left("story")).toBeNull();
    expect(nativeCamera(values).mayHoldPhoto).toBe(false);
  });

  it("puts such a photo into the draft as the composer opens", async () => {
    const { camera } = fakeCamera({ kind: "closed" });
    await setup({ ...camera, left: async (use) => (use === "post" ? PHOTO : null) });
    expect(await taken()).toBeOnTheScreen();
  });
});
