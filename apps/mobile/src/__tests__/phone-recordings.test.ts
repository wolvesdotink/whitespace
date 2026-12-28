// The videos and sound of the phone builds: which files are copied, which are
// refused before a copy begins, and which are closed or deleted afterwards.
// The copy itself is crates/ws-native's, and no test here opens a picker.

import type { WhitespaceCrypto } from "@whitespace/crypto";
import * as files from "expo-file-system";
import * as picker from "expo-image-picker";
import { Platform } from "react-native";
import { filmed, systemCamera } from "../photos/nativePhotos";
import { nativeRecordings } from "../recordings/nativeRecordings";
import type { PickedRecording } from "../recordings/prepare";
import { flush } from "../testing/manualClock";
import { memoryStorage } from "../testing/memoryStorage";

const mockOpen = jest.fn();
const mockMicrophone = jest.fn(() => false);
jest.mock("expo", () => ({
  ...jest.requireActual("expo"),
  requireNativeModule: () => ({ open: mockOpen, asksForMicrophone: mockMicrophone }),
}));
/** The files in the folder of the pickers. */
let mockLeft: { uri: string; size: number }[] = [];
jest.mock("expo-file-system", () => {
  class Entry {
    exists = true;
    size = 5000;
    uri: string;
    constructor(...parts: { toString(): string }[]) {
      this.uri = parts.join("/");
    }
    get name() {
      return this.uri.split("/").at(-1);
    }
    toString() {
      return this.uri;
    }
    list = () => mockLeft.map((left) => Object.assign(new Entry(left.uri), left));
    static pickFileAsync = jest.fn();
  }
  return {
    File: Entry,
    Directory: Entry,
    Paths: { cache: "file:///app/Caches", availableDiskSpace: 1e12 },
  };
});
jest.mock("expo-image-picker", () => ({
  ...jest.requireActual("expo-image-picker"),
  getCameraPermissionsAsync: jest.fn(async () => ({ granted: true })),
  requestCameraPermissionsAsync: jest.fn(async () => ({ granted: true })),
  launchCameraAsync: jest.fn(),
  launchImageLibraryAsync: jest.fn(),
}));

const [closePicked, copySound, copyVideo, removePickerCopy, removeLeftovers] = [
  jest.fn(),
  jest.fn(),
  jest.fn(),
  jest.fn(),
  jest.fn(),
];
const copies = { closePicked, copySound, copyVideo, removePickerCopy, removeLeftovers };
const phone = jest.mocked(picker);
const space = files.Paths as { availableDiskSpace: number };
const kitOf = (account: string, values = memoryStorage()) =>
  nativeRecordings(
    { copies: async () => copies, player: jest.fn() },
    {} as WhitespaceCrypto,
    systemCamera(values, "filming", filmed),
    account,
  );
const kit = kitOf("mira");
/** What the system's choice of files answers. */
const pickedFile = (uri: string) => ({ canceled: false, result: new files.File(uri) }) as never;
const copy = (picked: PickedRecording | null) => {
  if (picked === null) throw new Error("nothing was picked");
  return kit.copy(picked.blob, "post", new AbortController().signal, () => {});
};

afterEach(() => {
  jest.restoreAllMocks();
  space.availableDiskSpace = 1e12;
});

const video = { contentId: "c1", size: 4, durationMillis: 9000, width: 1080, height: 1920 };
const release = jest.fn(async () => {});
const file = { path: "/app/Caches/whitespace-recordings/a b.mp4" };
const copied = { kind: "copied", copy: { ...video, hiddenStart: false, file, release } };

describe("on Android", () => {
  /** What the person picks, as the phone's own code opens it. */
  async function picked(opened: object) {
    jest.replaceProperty(Platform, "OS", "android");
    jest.mocked(files.File.pickFileAsync).mockResolvedValue(pickedFile("content://media/video/7"));
    mockOpen.mockResolvedValue(opened);
    return kit.pick("post");
  }

  it("copies the open file, plays the copy by its address, and closes what was picked", async () => {
    copyVideo.mockResolvedValue(copied);
    const made = await copy(await picked({ name: "sea.mp4", size: 5000, source: "picked:3" }));
    expect(mockOpen).toHaveBeenCalledWith("content://media/video/7");
    const place = { source: "picked:3", folder: "/app/Caches/whitespace-recordings" };
    expect(copyVideo).toHaveBeenCalledWith(place, 600, expect.anything());
    expect(made).toMatchObject({
      contentId: "c1",
      picture: { width: 1080, height: 1920 },
      uri: "file:///app/Caches/whitespace-recordings/a%20b.mp4",
    });
    expect(closePicked).toHaveBeenCalledWith("picked:3");
    expect(removePickerCopy).not.toHaveBeenCalled();
  });

  it.each([
    ["is not on the phone", "not_on_phone", {}, 1e12],
    ["is over 1 GiB", "too_large", { size: 2 ** 30 + 1, source: "picked:1" }, 1e12],
    ["leaves no room", "no_room", { size: 1e9, source: "picked:1" }, 1.19e9],
  ])("refuses a file that %s before it writes a byte", async (_, why, opened, free) => {
    copyVideo.mockClear();
    closePicked.mockClear();
    space.availableDiskSpace = free;
    expect(await copy(await picked(opened))).toBe(why);
    expect(copyVideo).not.toHaveBeenCalled();
    expect(closePicked).toHaveBeenCalledTimes("source" in opened ? 1 : 0);
  });
});

it.each([
  ["gives", "mira", 1, 0],
  ["deletes, and never gives another account,", "jo", 0, 1],
])("%s the video of a run that the system ended", async (_, account, given, deleted) => {
  removePickerCopy.mockClear();
  const values = memoryStorage();
  phone.launchCameraAsync.mockReturnValueOnce(new Promise(() => undefined));
  void kitOf("mira", values).film?.open("post");
  await flush();
  jest.replaceProperty(Platform, "OS", "android");
  const folder = "file:///app/Caches/ImagePicker";
  mockLeft = [
    { uri: `${folder}/7.jpeg`, size: 9 },
    { uri: `${folder}/8.mp4`, size: 0 },
    { uri: `${folder}/9.mp4`, size: 9 },
  ];
  const { film } = kitOf(account, values);
  const left = [await film?.left("story"), await film?.left("post"), await film?.left("post")];
  await flush();
  const source = "/app/Caches/ImagePicker/9.mp4";
  expect(left.flatMap((one) => (one ? [one.blob] : []))).toEqual(
    given === 1 ? [expect.objectContaining({ source })] : [],
  );
  expect(removePickerCopy.mock.calls.map(([path]) => path)).toEqual(deleted === 1 ? [source] : []);
});

describe("on an iPhone", () => {
  const folders = ["/app/Caches/ImagePicker", "/app/Caches/../../tmp"];

  it("deletes the picker's copy after a refusal, a stop and a mistake", async () => {
    const asset = { uri: "file:///app/Caches/ImagePicker/1%202.mov", width: 1, height: 1 };
    phone.launchImageLibraryAsync.mockResolvedValue({ canceled: false, assets: [asset] });
    for (const [answer, made] of [
      [Promise.resolve({ kind: "refused", code: "unsupported_codec" }), "codec"],
      [Promise.resolve({ kind: "aborted" }), null],
    ] as const) {
      removePickerCopy.mockClear();
      copyVideo.mockReturnValueOnce(answer);
      expect(await copy(await kit.pick("post"))).toBe(made);
      expect(removePickerCopy).toHaveBeenCalledWith("/app/Caches/ImagePicker/1 2.mov", folders);
    }
    removePickerCopy.mockClear();
    copyVideo.mockRejectedValueOnce(new Error("no thread"));
    await expect(copy(await kit.pick("post"))).rejects.toThrow("no thread");
    expect(removePickerCopy).toHaveBeenCalledTimes(1);
  });

  it("takes a sound from Files", async () => {
    jest
      .mocked(files.File.pickFileAsync)
      .mockResolvedValue(pickedFile("file:///app/tmp/x-Inbox/rain.m4a"));
    copyVideo.mockResolvedValue({ kind: "refused", code: "no_video_track" });
    copySound.mockResolvedValue(copied);
    const picked = (await kit.pickFile?.("post")) ?? null;
    expect(picked?.name).toBe("rain.m4a");
    expect(await copy(picked)).toMatchObject({ contentId: "c1", picture: null });
    expect(removePickerCopy).toHaveBeenCalledWith("/app/tmp/x-Inbox/rain.m4a", folders);
  });

  it("says why before the system asks for the microphone, and films no longer than a post takes", async () => {
    expect(await kit.film?.asks()).toBe(false);
    mockMicrophone.mockReturnValueOnce(true);
    expect(await kit.film?.asks()).toBe(true);
    const asset = { uri: "file:///app/Caches/ImagePicker/3.mov", width: 1, height: 1 };
    phone.launchCameraAsync.mockResolvedValueOnce({ canceled: false, assets: [asset] });
    expect(await kit.film?.open("post")).toMatchObject({ kind: "taken" });
    const asked = { mediaTypes: ["videos"], videoMaxDuration: 600 };
    expect(phone.launchCameraAsync).toHaveBeenCalledWith(asked);
  });
});
