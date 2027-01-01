// The player of the phone builds as a person meets it, with stand-ins for the
// system's player (expo-video) and for what feeds it, whose own tests are in
// packages/crypto.

import type { RecordingRead } from "@whitespace/crypto/feed";
import { feedPhone } from "@whitespace/crypto/phone-feed";
import { MESSAGES } from "@whitespace/i18n";
import { File } from "expo-file-system";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { useState } from "react";
import { AccessibilityInfo, View } from "react-native";
import { attachKept } from "../player/kept";
import { RecordingPlayer } from "../player/RecordingPlayer";
import type { PostRecording } from "../player/read";
import { storesFor } from "../state/accountStores";
import type { ImageStore } from "../state/images";
import { flush } from "../testing/manualClock";
import { memoryApi } from "../testing/memoryApi";
import { renderScreens, turnApp } from "../testing/screens";

jest.mock("../recordings/offered", () => ({ RECORDINGS_OFFERED: true }));

/** What the system's player does of its own accord, and what it was told. */
class MockPlayer {
  currentTime = 0;
  duration = 0;
  playing = false;
  muted = false;
  status = "loading";
  released = false;
  bufferOptions = {};
  sources: { uri: string }[];
  #heard = new Map<string, () => void>();
  constructor(source: { uri: string }) {
    this.sources = [source];
    mockPlayers.push(this);
  }
  addListener(name: string, heard: () => void) {
    this.#heard.set(name, heard);
  }
  async replaceAsync(source: { uri: string }) {
    this.sources.push(source);
    this.currentTime = 0;
  }
  play() {
    this.playing = true;
  }
  pause() {
    this.playing = false;
  }
  release() {
    this.released = true;
  }
  /** Something happened to it, as `name` says. */
  async tells(name: string, now: Partial<MockPlayer> = {}) {
    await act(async () => {
      Object.assign(this, now);
      this.#heard.get(name)?.();
    });
  }
}
const mockPlayers: MockPlayer[] = [];
jest.mock("expo-video", () => ({
  createVideoPlayer: (source: { uri: string }) => new MockPlayer(source),
  VideoView: jest.requireActual("react-native").View,
}));

const en = MESSAGES.en;
const feeds: {
  play: (address: string, begin: number) => void;
  failed: Parameters<typeof feedPhone>[3];
  from: () => number;
  box: () => object;
  quality: unknown;
  open: () => Promise<unknown>;
  gaveUp: jest.Mock;
  detach: jest.Mock;
  choose: jest.Mock;
}[] = [];
beforeEach(() => {
  mockPlayers.length = 0;
  feeds.length = 0;
  jest.mocked(feedPhone).mockImplementation((read, { from, box, quality }, play, failed) => {
    const feed = {
      ...{ play, failed, from, box, quality, open: () => read(new AbortController().signal) },
      ...{ gaveUp: jest.fn(), detach: jest.fn(), choose: jest.fn() },
    };
    feeds.push(feed);
    return feed;
  });
});

const recording = (medium: PostRecording["medium"], title = ""): PostRecording => ({
  ...{ medium, title, original: "aa", altText: "", picture: null, ratio: 0.5, seconds: 100 },
  ...{
    removed: false,
    open: {
      account: "a".repeat(32),
      read: async (): Promise<RecordingRead> => ({ kind: "failed", failure: "missing" }),
    },
  },
});

let setNear: (near: boolean) => void = () => {};
function Page({ recordings, store }: { recordings: PostRecording[]; store: ImageStore }) {
  const [near, set] = useState(true);
  setNear = set;
  return recordings.map((one, index) => (
    <RecordingPlayer
      key={one.medium}
      recording={one}
      store={store}
      near={near}
      testID={`r${index}`}
    />
  ));
}
async function show(...recordings: PostRecording[]) {
  const { api } = memoryApi();
  const { images } = storesFor(api);
  const index = () => <Page recordings={recordings} store={images} />;
  await renderScreens(api, { index }, "/");
}

const button = (id: keyof typeof en, of = "r0") =>
  within(screen.getByTestId(of)).getByRole("button", { name: en[id] });
const press = (id: keyof typeof en, of?: string) => fireEvent.press(button(id, of));
const slider = () => screen.getByRole("adjustable", { name: en["recording.position"] });

/** Presses play, and lets the system's player begin. */
async function plays(place = 0) {
  await press("recording.play", `r${place}`);
  await act(async () => feeds.at(-1)?.play("http://127.0.0.1:1/s/list", 0.5));
  const player = mockPlayers.at(-1);
  if (player === undefined) throw new Error("no player");
  await player.tells("sourceLoad", { duration: 100.5 });
  await player.tells("playingChange", { status: "readyToPlay" });
  return player;
}

it("loads nothing before a press, waits for bytes, and says where it is", async () => {
  await show(recording("video"));
  expect(feeds).toEqual([]);
  expect(screen.getByText("1:40")).toBeOnTheScreen();
  await press("recording.play");
  expect(screen.getByText(en["recording.loading"])).toBeOnTheScreen();
  expect(mockPlayers).toEqual([]);
  await act(async () => feeds[0]?.play("http://127.0.0.1:1/s/list", 0.5));
  const [player] = mockPlayers;
  expect(player).toMatchObject({ playing: true, currentTime: 0.5 });
  expect(player?.sources).toEqual([{ uri: "http://127.0.0.1:1/s/list", contentType: "hls" }]);
  await player?.tells("sourceLoad", { duration: 100.5 });
  await player?.tells("timeUpdate", { currentTime: 61.5 });
  expect(screen.getByLabelText("1:01 of 1:40")).toBeOnTheScreen();
  await press("recording.pause");
  expect(player?.playing).toBe(false);
  expect(button("recording.play")).toBeOnTheScreen();
});

it("takes the quality of the settings, and another one for the video on screen", async () => {
  const { api } = memoryApi();
  const { images, quality } = storesFor(api);
  quality.choose("sparing");
  const version = (lines: number) =>
    ({ width: lines, height: lines * 2 }) as Extract<
      RecordingRead,
      { kind: "ready" }
    >["versions"][0];
  const ready = {
    ...{ kind: "ready", versions: [version(360), version(1080)], peaks: null },
    load: async () => ({ ok: false, reason: "not_served", attempts: [] }),
  } as const satisfies RecordingRead;
  const open = { account: "a".repeat(32), read: async () => ready };
  const index = () => <Page recordings={[{ ...recording("video"), open }]} store={images} />;
  await renderScreens(api, { index }, "/");
  const player = await plays();
  expect(feeds[0]?.quality).toBe("sparing");
  expect(player.bufferOptions).toEqual({ preferredForwardBufferDuration: 6 });
  await act(async () => void (await feeds[0]?.open()));
  const pill = (name: string) => screen.queryByRole("button", { name });
  expect(pill("1080p")).toBeNull();
  await press("recording.quality");
  await fireEvent.press(screen.getByRole("button", { name: "1080p" }));
  expect(feeds[0]?.choose).toHaveBeenLastCalledWith(1080);
  expect(pill("1080p")).toBeNull();
  await act(async () => feeds[0]?.play("http://127.0.0.1:1/s/other", 0.5));
  expect(player.bufferOptions).toEqual({});

  await press("recording.quality");
  await fireEvent.press(screen.getByRole("button", { name: en["quality.sparing"] }));
  expect(feeds[0]?.choose).toHaveBeenLastCalledWith("sparing");
});

it("begins again at the same place when the system's player gave up", async () => {
  await show(recording("video"));
  const player = await plays();
  await player.tells("timeUpdate", { currentTime: 30.5 });
  await player.tells("statusChange", { status: "error", playing: false, currentTime: 0 });
  expect(feeds[0]?.gaveUp).toHaveBeenLastCalledWith(30, false);
  expect(screen.getByText(en["recording.loading"])).toBeOnTheScreen();
  await act(async () => feeds[0]?.play("http://127.0.0.1:2/s/list", 0.5));
  expect(player.sources).toHaveLength(2);
  expect(player).toMatchObject({ playing: true, currentTime: 30.5 });
  await fireEvent(slider(), "accessibilityAction", { nativeEvent: { actionName: "decrement" } });
  await player.tells("statusChange", { status: "error", playing: false });
  expect(feeds[0]?.gaveUp).toHaveBeenLastCalledWith(25, true);
  await player.tells("statusChange");
  expect(feeds[0]?.gaveUp).toHaveBeenLastCalledWith(25, false);
});

it("keeps the place while another version takes over, whatever the system says meanwhile", async () => {
  await show(recording("video"));
  const player = await plays();
  await player.tells("timeUpdate", { currentTime: 61.5 });
  let replaced = () => {};
  player.replaceAsync = () => new Promise((resolve) => (replaced = resolve));
  await act(async () => feeds[0]?.play("http://127.0.0.1:1/s/other", 0.5));
  await player.tells("sourceLoad", { currentTime: 0, status: "loading" });
  await act(async () => replaced());
  expect(player).toMatchObject({ playing: true, currentTime: 61.5 });
  await player.tells("statusChange", { status: "readyToPlay" });
  await player.tells("timeUpdate", { currentTime: 62.5 });
  expect(screen.getByLabelText("1:02 of 1:40")).toBeOnTheScreen();
});

it("says why nothing plays, and tries again where that can help", async () => {
  await show(recording("video"));
  const player = await plays();
  await act(async () => feeds[0]?.failed("unreachable"));
  expect(player.released).toBe(true);
  expect(screen.getByText("This video could not be loaded.")).toBeOnTheScreen();
  await press("common.tryAgain");
  await act(async () => feeds[1]?.failed("missing"));
  expect(
    screen.getByText("This video is no longer kept where it was published."),
  ).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
});

it("ends once its post is no longer near, and goes on from there", async () => {
  await show(recording("video"));
  const player = await plays();
  await player.tells("timeUpdate", { currentTime: 30.5 });
  await act(async () => setNear(false));
  expect(player.released).toBe(true);
  expect(feeds[0]?.detach).toHaveBeenCalled();
  await act(async () => setNear(true));
  await plays();
  expect(feeds[1]?.from()).toBe(30);
  expect(mockPlayers[1]?.currentTime).toBe(30.5);
});

it("plays one at a time, and shows no video for a sound", async () => {
  await show(recording("video", ""), recording("sound", "Rain"));
  const video = await plays(0);
  expect(screen.getByRole("image", { name: en["recording.videoWithoutAlt"] })).toBeOnTheScreen();
  const sound = await plays(1);
  expect([video.playing, sound.playing]).toEqual([false, true]);
  expect(
    within(screen.getByTestId("r1")).queryByLabelText("Rain", { includeHiddenElements: true }),
  ).toBeNull();
  expect(button("recording.play", "r0")).toBeOnTheScreen();
});

it("goes where a finger lets go of the slider, or a screen reader sends it", async () => {
  await show(recording("sound", "Rain"));
  const player = await plays();
  await fireEvent(slider(), "layout", { nativeEvent: { layout: { width: 216 } } });
  const at = (locationX: number) => ({ nativeEvent: { locationX } });
  await fireEvent(slider(), "responderGrant", at(8));
  await fireEvent(slider(), "responderMove", at(108));
  expect(player.currentTime).toBe(0.5);
  await fireEvent(slider(), "responderRelease", at(108));
  expect(player.currentTime).toBe(50.5);
  const more = { nativeEvent: { actionName: "increment" } };
  await fireEvent(slider(), "accessibilityAction", more);
  expect(player.currentTime).toBe(55.5);
  expect(slider().props["accessibilityValue"]).toEqual({ text: "0:55 of 1:40" });
});

it("begins from the start after the end", async () => {
  await show(recording("sound", "Rain"));
  const player = await plays();
  await player.tells("playToEnd", { playing: false, currentTime: 100.5 });
  await press("recording.play");
  expect(player).toMatchObject({ playing: true, currentTime: 0.5 });
});

it("keeps the controls while it waits for bytes or a finger holds them, and brings them back at a tap", async () => {
  jest.useFakeTimers();
  try {
    jest.spyOn(AccessibilityInfo, "isScreenReaderEnabled").mockResolvedValueOnce(false);
    await show(recording("video"));
    await press("recording.play");
    await act(() => jest.advanceTimersByTimeAsync(9000));
    expect(button("recording.pause")).toBeVisible();
    await act(async () => feeds[0]?.play("http://127.0.0.1:1/s/list", 0.5));
    const [player] = mockPlayers;
    await player?.tells("sourceLoad", { duration: 100.5 });
    await player?.tells("playingChange", { status: "readyToPlay" });
    for (const one of screen.getAllByLabelText(en["recording.videoWithoutAlt"])) {
      await fireEvent(one, "firstFrameRender");
    }
    await fireEvent(slider(), "touchStart");
    await act(() => jest.advanceTimersByTimeAsync(9000));
    expect(button("recording.pause")).toBeVisible();
    await fireEvent(slider(), "touchEnd");
    await act(() => jest.advanceTimersByTimeAsync(9000));
    expect(button("recording.pause")).not.toBeVisible();
    await fireEvent.press(screen.getByTestId("r0-tap"));
    expect(button("recording.pause")).toBeVisible();
    expect(player?.playing).toBe(true);
    await fireEvent.press(screen.getByTestId("r0-tap"));
    expect(player?.playing).toBe(false);
  } finally {
    jest.useRealTimers();
  }
});

it("has its controls under a picture too low for them", async () => {
  await show({ ...recording("video"), ratio: 1.8 });
  const under = en["recording.video"].replace("{length}", "1:40");
  expect(screen.queryByText(under)).toBeNull();
  const frame = screen.getByTestId("r0-tap").parent;
  if (frame === null) throw new Error("no frame");
  await fireEvent(frame, "layout", { nativeEvent: { layout: { width: 180 } } });
  expect(screen.getByText(under)).toBeOnTheScreen();
});

it("fills the screen with the same controls, and plays on", async () => {
  await show(recording("video"));
  const player = await plays();
  await press("recording.fullScreen");
  expect(slider()).toBeOnTheScreen();
  await press("recording.fullScreenExit");
  expect(button("recording.fullScreen")).toBeOnTheScreen();
  expect([player.playing, mockPlayers.length]).toEqual([true, 1]);
});

it("pauses a sound as the app leaves the screen, and waits for a press after that", async () => {
  await show(recording("sound", "Rain"));
  const player = await plays();
  await turnApp("background");
  expect(player.playing).toBe(false);
  await turnApp("active");
  expect(player.playing).toBe(false);
  expect(button("recording.play")).toBeOnTheScreen();
});

afterEach(() => jest.useRealTimers());
let setPlays: (plays: boolean) => void = () => {};
/** A video as the viewer of stories shows it, which says when it plays. */
function Viewer({ open, store, heard }: ViewerProps) {
  const [playing, set] = useState(true);
  setPlays = set;
  return (
    <RecordingPlayer
      recording={{ ...recording("video"), open }}
      store={store}
      near
      testID="r0"
      drive={{
        playing,
        onPlaying: (plays) => {
          heard.push(plays);
          set(plays);
        },
        onEnd: () => heard.push("end"),
        onTap: (across) => heard.push(across),
      }}
      over={<View testID="words" />}
    />
  );
}
type ViewerProps = { open: PostRecording["open"]; store: ImageStore; heard: unknown[] };
async function driven(open: PostRecording["open"]) {
  const { api } = memoryApi();
  const heard: unknown[] = [];
  const { images } = storesFor(api);
  const index = () => <Viewer open={open} store={images} heard={heard} />;
  await renderScreens(api, { index }, "/");
  return { heard, set: (plays: boolean) => act(async () => setPlays(plays)) };
}

it("plays a story as its viewer says, without sound, and tells it of a tap, a stop and the end", async () => {
  const { heard, set } = await driven(recording("video").open);
  await act(async () => feeds[0]?.play("http://127.0.0.1:1/s/list", 0));
  const [player] = mockPlayers;
  if (player === undefined) throw new Error("no player");
  expect(player).toMatchObject({ playing: true, muted: true });
  expect(screen.getByTestId("words")).toBeOnTheScreen();
  await player.tells("sourceLoad", { duration: 100 });
  await player.tells("playingChange", { status: "readyToPlay" });
  expect(screen.queryByRole("button", { name: en["recording.pause"] })).toBeNull();
  await set(false);
  expect(player.playing).toBe(false);
  await set(true);
  expect(player.playing).toBe(true);
  expect(heard).toEqual([]);

  const picture = screen.getByTestId("r0-tap");
  await fireEvent(picture, "layout", { nativeEvent: { layout: { width: 200 } } });
  await fireEvent.press(picture, { nativeEvent: { locationX: 150 } });
  jest.useFakeTimers();
  const wait = () => act(async () => jest.advanceTimersByTime(400));
  // It ran out of bytes for a moment, and says so as it has them again.
  await player.tells("playingChange", { playing: false });
  await player.tells("playingChange", { playing: true });
  await wait();
  await player.tells("playingChange", { playing: false, status: "loading" });
  await wait();
  expect(heard).toEqual([0.75]);
  // A call that comes in.
  await player.tells("playingChange", { status: "readyToPlay" });
  await wait();
  expect(heard).toEqual([0.75, false]);
  // Played on by the button of a headset.
  await player.tells("playingChange", { playing: true });
  expect(heard).toEqual([0.75, false, true]);
  await turnApp("background");
  await set(true);
  // A player stops at its end before it says so.
  await player.tells("playingChange", { playing: false });
  await player.tells("playToEnd");
  await wait();
  expect(heard).toEqual([0.75, false, true, false, "end"]);
});

it("counts a stop from the last one, and no longer once the person pressed", async () => {
  await show(recording("video"));
  const player = await plays();
  jest.useFakeTimers();
  const wait = (ms: number) => act(async () => jest.advanceTimersByTime(ms));
  const stops = () => player.tells("playingChange", { playing: false });
  await stops();
  // A start in between is over by the time that its event comes.
  await stops();
  await wait(300);
  await player.tells("playingChange", { playing: true });
  await stops();
  await wait(300);
  expect(button("recording.pause")).toBeOnTheScreen();
  await wait(100);
  expect(button("recording.play")).toBeOnTheScreen();

  await press("recording.play");
  await press("recording.pause");
  await stops();
  await press("recording.play");
  // The system has not begun yet.
  Object.assign(player, { playing: false });
  await wait(400);
  expect(button("recording.pause")).toBeOnTheScreen();
});

it("plays a kept video from a file that goes with the player", async () => {
  const { set } = await driven({ file: async () => Uint8Array.of(1, 2, 3) });
  await flush();
  const uri = mockPlayers[0]?.sources[0]?.uri ?? "";
  expect(uri).toMatch(/\/whitespace-recordings\/[0-9a-f]{32}\.mp4$/);
  expect(await new File(uri).bytes()).toEqual(Uint8Array.of(1, 2, 3));
  await set(false);
  expect(new File(uri).exists).toBe(true);
  await screen.unmount();
  expect(new File(uri).exists).toBe(false);
});

it.each([
  [
    "throws",
    () => () => {
      throw new Error("no player");
    },
  ],
  [
    "fails at once",
    (stop: () => void) => () => {
      stop();
      return () => {};
    },
  ],
])("deletes the file of a kept video when the player %s", async (_, playOf) => {
  let uri = "";
  const failed = jest.fn();
  const play = playOf(() => detach());
  const detach = attachKept(
    async () => Uint8Array.of(1),
    (address) => {
      uri = address;
      expect(new File(uri).exists).toBe(true);
      return play();
    },
    failed,
  );
  await flush();
  expect(uri).not.toBe("");
  expect(new File(uri).exists).toBe(false);
});
