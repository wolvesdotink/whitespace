// The videos and sound of the phone builds: which files are copied, which are
// refused before a copy begins, and which are closed or deleted afterwards.
// The copy itself is crates/ws-native's, and no test here opens a picker.

import type { WhitespaceCrypto } from "@whitespace/crypto";
import * as files from "expo-file-system";
import * as picker from "expo-image-picker";
import { Platform } from "react-native";
import { photoCamera, systemCamera } from "../photos/nativePhotos";
import { clearPicked, nativePickSmallFile, nativeRecordings } from "../recordings/nativeRecordings";
import type { PickedRecording } from "../recordings/prepare";
import { flush } from "../testing/manualClock";
import { memoryStorage } from "../testing/memoryStorage";

const mockOpen = jest.fn();
const mockMicrophone = jest.fn(() => false);
const mockConverter = { look: jest.fn(), convert: jest.fn(), share: jest.fn(), stop: jest.fn() };
jest.mock("expo", () => ({
  ...jest.requireActual("expo"),
  requireNativeModule: () => ({
    ...{ open: mockOpen, asksForMicrophone: mockMicrophone },
    ...mockConverter,
  }),
}));
/** The files in the folder of the pickers. */
let mockLeft: { uri: string; size: number }[] = [];
const mockDeleted: string[] = [];
/** The bytes of the picked video and of what became of it, by the start of the address. */
const mockBytes: Record<string, Uint8Array> = {};
jest.mock("expo-file-system", () => {
  class Entry {
    exists = true;
    size = 5000;
    uri: string;
    private readonly data: Uint8Array | undefined;
    constructor(...parts: { toString(): string }[]) {
      this.uri = parts.join("/");
      this.data = mockBytes[this.uri.split(":")[0] ?? ""];
    }
    open() {
      const handle = {
        offset: 0,
        readBytes: async (length: number) =>
          this.data?.slice(handle.offset, handle.offset + length) ?? new Uint8Array(),
        close: () => {},
      };
      return handle;
    }
    get name() {
      return this.uri.split("/").at(-1);
    }
    toString() {
      return this.uri;
    }
    bytes = async () => new Uint8Array([1, 2]);
    delete = () => void mockDeleted.push(this.uri);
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
const load = { copies: async () => copies, player: jest.fn() };
const kit = nativeRecordings(load, {} as WhitespaceCrypto, systemCamera(memoryStorage()), "mira");
/** What the system's choice of files answers. */
const pickedFile = (uri: string) => ({ canceled: false, result: new files.File(uri) }) as never;
const copy = (picked: PickedRecording | null) => {
  if (picked === null) throw new Error("nothing was picked");
  return kit.copy(picked.blob, "post", new AbortController().signal, () => {});
};

afterEach(() => {
  jest.restoreAllMocks();
  mockDeleted.length = 0;
  for (const scheme of Object.keys(mockBytes)) delete mockBytes[scheme];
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

/** A video with its tracks behind the pictures, whose box has a 64-bit length. */
function mp4(withSound: boolean, toTheEnd = false): Uint8Array {
  const text = (words: string) => [...words].map((letter) => letter.charCodeAt(0));
  const pictures = [0, 0, 0, 1, ...text("mdat"), 0, 0, 0, 0, 0, 0, 0, 20, 9, 9, 9, 9];
  const kind = (of: string) => [0, 0, 0, 24, ...text("hdlr"), 0, 0, 0, 0, 0, 0, 0, 0, ...text(of)];
  const tracks = [...kind("vide"), 0, 0, 0, 0, ...(withSound ? kind("soun") : [])];
  const size = toTheEnd ? 0 : 8 + tracks.length;
  return Uint8Array.from([...pictures, 0, 0, 0, size, ...text("moov"), ...tracks]);
}

describe.each(["android", "ios"] as const)("a video that the hub does not take, on %s", (os) => {
  const sea = { uri: "content://media/video/7", size: 1e8, source: "picked:3" };
  const picked = (blob: typeof sea) => ({
    name: "sea.mp4",
    blob: { ...blob, release: async () => {} },
  });
  const facts = { width: 3840, height: 2160, durationMillis: 60_000, frames: 7200 };
  const refused = { kind: "refused", code: "unsupported_codec" };
  const converted = "file:///app/Caches/whitespace-recordings/";

  beforeEach(() => {
    jest.replaceProperty(Platform, "OS", os);
    copyVideo.mockReset().mockResolvedValueOnce(refused).mockResolvedValue(copied);
    mockConverter.look.mockReset().mockResolvedValue(facts);
    mockConverter.convert.mockReset().mockResolvedValue(true);
    Object.assign(mockBytes, { content: mp4(true), file: mp4(true) });
  });

  it("is converted and copied, and only its clean copy stays", async () => {
    const shares: unknown[] = [];
    const { blob } = picked(sea);
    const signal = new AbortController().signal;
    const made = await kit.copy(blob, "post", signal, (...told) => shares.push(told));
    expect(made).toMatchObject({ contentId: "c1" });
    const [from, target, ...asked] = mockConverter.convert.mock.calls[0] ?? [];
    expect(from).toBe("content://media/video/7");
    expect(asked).toEqual([1920, 1080, 8_000_000, 60]);
    expect(copyVideo.mock.calls.map(([place]) => place.source)).toEqual(["picked:3", target]);
    expect(mockDeleted).toEqual([`file://${target}`]);
    expect(shares).toEqual([[0, true]]);
  });

  it("gets at most twice its own bits per second, is not enlarged, and keeps its pictures", async () => {
    const small = { width: 607, height: 1080, durationMillis: 10_000, frames: 600 };
    mockConverter.look.mockResolvedValue(small);
    await copy(picked({ ...sea, size: 1e6 }));
    expect(mockConverter.convert.mock.calls[0]?.slice(2)).toEqual([608, 1080, 1_600_000, null]);
  });

  it.each([
    ["too long", { durationMillis: 600_001 }, 1e12, "too_long"],
    ["too wide", { width: 6000 }, 1e12, "shape"],
    ["without a size", { width: 0, height: 0 }, 1e12, "codec"],
    // 60 seconds of 8 Mbit/s and the sound, twice, and the reserve.
    ["larger than the free space", {}, 3.2e8, { noRoomFor: 123_840_000 }],
  ])("is refused before the work if it is %s", async (_, other, free, why) => {
    mockConverter.look.mockResolvedValue({ ...facts, ...other });
    space.availableDiskSpace = free;
    expect(await copy(picked(sea))).toEqual(why);
    expect(mockConverter.convert).not.toHaveBeenCalled();
  });

  it("keeps the reason it was refused for if the phone cannot convert it, or not well enough", async () => {
    mockConverter.convert.mockResolvedValueOnce(false);
    expect(await copy(picked(sea))).toBe("codec");
    copyVideo.mockResolvedValueOnce(refused);
    copyVideo.mockResolvedValueOnce({ kind: "refused", code: "over_bitrate" });
    expect(await copy(picked(sea))).toBe("codec");
    expect(mockDeleted).toEqual([converted, converted].map((at) => expect.stringContaining(at)));
  });

  it.each([
    ["shorter", { durationMillis: 59_000 }],
    ["smaller", { width: 1080, height: 608 }],
  ])("keeps that reason if the result is %s than asked for", async (_, other) => {
    mockConverter.look.mockResolvedValueOnce(facts).mockResolvedValueOnce({ ...facts, ...other });
    expect(await copy(picked(sea))).toBe("codec");
  });

  it.each([
    ["was lost on the way", mp4(true), false],
    ["was never there", mp4(false), true],
    ["was never there, and the tracks reach to the end of the file", mp4(false, true), true],
    ["may have been lost, in a file that ends too early", mp4(false).slice(0, -1), false],
  ])("is published without sound only if none was lost: it %s", async (_, content, isTaken) => {
    Object.assign(mockBytes, { content, file: mp4(false) });
    const made = await copy(picked({ ...sea, size: content.length }));
    expect(made).toEqual(isTaken ? expect.objectContaining({ contentId: "c1" }) : "codec");
  });

  it("leaves nothing behind once the person stops it", async () => {
    let end = (_: boolean) => {};
    mockConverter.convert.mockReturnValue(new Promise((resolve) => (end = resolve)));
    mockConverter.stop.mockImplementation(async () => end(false));
    const { blob } = picked(sea);
    const stop = new AbortController();
    const work = kit.copy(blob, "post", stop.signal, () => {});
    await flush();
    expect(mockDeleted).toEqual([]);
    stop.abort();
    expect(await work).toBeNull();
    expect(mockDeleted).toEqual([expect.stringContaining(converted)]);
  });

  it("is refused as it is if a conversion cures nothing", async () => {
    copyVideo.mockReset().mockResolvedValue({ kind: "refused", code: "malformed" });
    expect(await copy(picked(sea))).toBe("layout");
    expect(mockConverter.convert).not.toHaveBeenCalled();
  });
});

describe.each([
  ["photo", photoCamera],
  [
    "video",
    (camera: ReturnType<typeof systemCamera>, account: string) =>
      nativeRecordings(load, {} as WhitespaceCrypto, camera, account).film,
  ],
])("the %s of a run that the system ended", (_, cameraOf) => {
  const folder = "file:///app/Caches/ImagePicker";

  /** The camera of `account` in the run after Mira's, once she picked one file more. */
  async function next(account: string, size = 9) {
    const values = memoryStorage();
    mockLeft = [{ uri: `${folder}/picked`, size: 9 }];
    phone.launchCameraAsync.mockReturnValueOnce(new Promise(() => undefined));
    void cameraOf(systemCamera(values), "mira")?.open("post");
    await flush();
    mockLeft = [...mockLeft, { uri: `${folder}/taken`, size }];
    const system = systemCamera(values);
    expect(system.mayHold).toBe(true);
    mockLeft = [{ uri: `${folder}/picked later`, size: 9 }, ...mockLeft];
    return { camera: cameraOf(system, account), values };
  }

  it("goes once to the writer that asked for it", async () => {
    removePickerCopy.mockClear();
    const { camera, values } = await next("mira");
    expect(await camera?.left("story")).toBeNull();
    const taken = await camera?.left("post");
    expect(mockDeleted).toEqual([]);
    taken?.blob.release?.();
    await flush();
    expect([...mockDeleted, ...removePickerCopy.mock.calls.map(([path]) => path)]).toEqual([
      expect.stringMatching(/\/ImagePicker\/taken$/),
    ]);
    expect(await camera?.left("post")).toBeNull();
    expect(systemCamera(values).mayHold).toBe(false);
  });

  it("is nothing if the camera took none", async () => {
    const { camera } = await next("mira", 0);
    expect(await camera?.left("post")).toBeNull();
  });

  it("is deleted, and never given, once another account is there", async () => {
    const { camera } = await next("jo");
    expect(mockDeleted).toEqual([`${folder}/taken`]);
    expect(await camera?.left("post")).toBeNull();
  });
});

describe("on an iPhone", () => {
  const folders = ["/app/Caches/ImagePicker", "/app/Caches/../../tmp"];

  it("deletes the picker's copy after a refusal, a stop and a mistake", async () => {
    const asset = { uri: "file:///app/Caches/ImagePicker/1%202.mov", width: 1, height: 1 };
    phone.launchImageLibraryAsync.mockResolvedValue({ canceled: false, assets: [asset] });
    for (const [answer, made] of [
      [Promise.resolve({ kind: "refused", code: "malformed" }), "layout"],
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

  it("reads a small file and deletes its copy, also one that an ended run left", async () => {
    const left = "file:///app/Caches/../../tmp";
    mockLeft = ["x-Inbox", "other"].map((name) => ({ uri: `${left}/${name}`, size: 0 }));
    clearPicked();
    expect(mockDeleted).toEqual([`${left}/x-Inbox`]);
    // A folder that does not read keeps no app from starting.
    jest.spyOn(mockLeft, "map").mockImplementationOnce(() => {
      throw new Error("no folder");
    });
    clearPicked();
    const picked = pickedFile("file:///app/tmp/x-Inbox/key.txt");
    const reads = jest.spyOn((picked as { result: files.File }).result, "bytes");
    jest.mocked(files.File.pickFileAsync).mockResolvedValue(picked);
    for (const [most, bytes] of [
      [5000, [1, 2]],
      // The size of the file above is one byte more.
      [4999, []],
    ] as const) {
      removePickerCopy.mockClear();
      expect(await nativePickSmallFile(load, most)).toEqual(new Uint8Array(bytes));
      expect(removePickerCopy).toHaveBeenCalledWith("/app/tmp/x-Inbox/key.txt", folders);
    }
    // The larger one was never read.
    expect(reads).toHaveBeenCalledTimes(1);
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
