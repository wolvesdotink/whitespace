// What the web build does with a video that the hub would refuse: when it
// converts it, and what a person reads where that fails. The browser suite
// converts a real one.

import type { WhitespaceCrypto } from "@whitespace/crypto";
import type * as CleanCopies from "@whitespace/crypto/clean-copy";
import { MESSAGES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { recordingRefusalText } from "../compose/RecordingDraft";
import type { RecordingRefusal } from "../recordings/prepare";
import { webRecordings } from "../recordings/webRecordings";

const [copyVideo, convertVideo, copySound] = [jest.fn(), jest.fn(), jest.fn()];
const load = async () =>
  ({ copyVideo, convertVideo, copySound }) as Partial<typeof CleanCopies> as typeof CleanCopies;

const SOURCE = Object.assign(new Blob(["....ftyp"]), {
  slice: () => ({ text: async () => "ftyp" }),
});

const refused = (code: CleanCopies.CopyRefusal) => ({ kind: "refused", code });
const copied = (width: number, height: number) => ({
  kind: "copied",
  copy: {
    ...{ file: new Blob(), release: jest.fn(async () => {}), contentId: "01", size: 5 },
    ...{ durationMillis: 1000, width, height, hasSound: true, hiddenStart: false },
  },
});

const told: [number, boolean | undefined][] = [];
const copy = () =>
  webRecordings(load, {} as WhitespaceCrypto, true).copy(
    ...([SOURCE, "post", new AbortController().signal] as const),
    (share, converted) => void told.push([share, converted]),
  );

beforeEach(() => {
  jest.resetAllMocks();
  told.length = 0;
  Object.assign(URL, { createObjectURL: () => "blob:copy" });
});

it("converts a video that the hub refuses for its picture, and no other", async () => {
  copyVideo.mockResolvedValue(copied(1280, 720));
  expect(await copy()).toMatchObject({ picture: { width: 1280 } });
  for (const [code, why] of [
    ["over_duration", "too_long"],
    ["unsupported_audio", "sound"],
  ] as const) {
    copyVideo.mockResolvedValue(refused(code));
    expect(await copy()).toBe(why);
  }
  expect(convertVideo).not.toHaveBeenCalled();

  convertVideo.mockImplementation(async (_crypto, _source, _most, _fits, { onProgress }) => {
    onProgress(0.5);
    return copied(1920, 1080);
  });
  for (const code of [
    ...(["unsupported_codec", "unsupported_profile", "over_dimensions"] as const),
    ...(["over_bitrate", "over_file_size"] as const),
  ]) {
    copyVideo.mockResolvedValue(refused(code));
    expect(await copy()).toMatchObject({ picture: { width: 1920 }, uri: "blob:copy" });
    expect(told.pop()).toEqual([0.5, true]);
  }
});

it("says what is wrong with the file where the browser cannot convert it", async () => {
  copyVideo.mockResolvedValue(refused("unsupported_codec"));
  for (const [made, why] of [
    [{ kind: "unable" }, "codec"],
    [refused("unexpected"), "codec"],
    [{ kind: "misfit" }, "shape"],
    // What only a look at the HEVC file shows.
    [refused("unsupported_audio"), "sound"],
    [refused("not_written"), "no_room"],
    [{ kind: "aborted" }, null],
  ] as const) {
    convertVideo.mockResolvedValue(made);
    expect(await copy()).toBe(why);
  }
});

it("names another browser, and the phone app unless the file is too large for it", () => {
  const intl = createIntl({ locale: "en", messages: MESSAGES.en });
  const text = (why: RecordingRefusal) => recordingRefusalText(intl, "walk.mov", why);
  expect(text("codec")).toMatch(/H\.264.*Another browser.*, or the app on a phone, may be able to/);
  expect(text("too_large")).toMatch(/1 GB.*Another browser that is up to date may be able to/);
  expect(text("sound")).not.toMatch(/browser/);
});
