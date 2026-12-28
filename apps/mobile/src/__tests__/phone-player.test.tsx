// The player of the phone builds as a person meets it, with stand-ins for the
// system's player (expo-video) and for what feeds it, whose own tests are in
// packages/crypto.

import type { RecordingRead } from "@whitespace/crypto/feed";
import { feedPhone } from "@whitespace/crypto/phone-feed";
import { MESSAGES } from "@whitespace/i18n";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { useState } from "react";
import { RecordingPlayer } from "../player/RecordingPlayer";
import type { PostRecording } from "../player/read";
import { storesFor } from "../state/accountStores";
import type { ImageStore } from "../state/images";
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
  gaveUp: jest.Mock;
  detach: jest.Mock;
}[] = [];
beforeEach(() => {
  mockPlayers.length = 0;
  feeds.length = 0;
  jest.mocked(feedPhone).mockImplementation((_, { from, box }, play, failed) => {
    const feed = { play, failed, from, box, gaveUp: jest.fn(), detach: jest.fn() };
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
  expect(screen.getByText("Video, 1:40")).toBeOnTheScreen();
  await press("recording.play");
  expect(screen.getByText(en["recording.loading"])).toBeOnTheScreen();
  expect(mockPlayers).toEqual([]);
  await act(async () => feeds[0]?.play("http://127.0.0.1:1/s/list", 0.5));
  const [player] = mockPlayers;
  expect(player).toMatchObject({ playing: true, currentTime: 0.5 });
  expect(player?.sources).toEqual([{ uri: "http://127.0.0.1:1/s/list", contentType: "hls" }]);
  await player?.tells("sourceLoad", { duration: 100.5 });
  await player?.tells("timeUpdate", { currentTime: 61.5 });
  expect(screen.getByText("1:01 of 1:40")).toBeOnTheScreen();
  await press("recording.pause");
  expect(player?.playing).toBe(false);
  expect(button("recording.play")).toBeOnTheScreen();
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
