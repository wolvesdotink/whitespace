// The worst-case content of docs/PLAN.md as a small hub in memory: long
// names, names from right to left, accounts without a picture, and photos
// that are nearly white, nearly black, without contrast, very wide and very
// tall. Every name is made up.

import {
  CJK_NAME,
  EMOJI_NAME,
  HEBREW_NAME,
  LONG_NAME,
  LONG_RTL_NAME,
  PANORAMA,
  SCREENSHOT,
  VERY_DARK,
  VERY_LIGHT,
} from "../../../../packages/ui/src/fixtures";
import type { PostImage } from "../../src/images/read";
import type { PostRecording } from "../../src/player/read";
import type { AccountApi, OwnComment, PostComment, Story } from "../../src/session/controller";
import { imagePost, memoryApi, OWN, photo, profileOf, textPost } from "../../src/testing/memoryApi";
import { NOW } from "./names";

const LONG = "b".repeat(32);
const HEBREW = "c".repeat(32);
const ARABIC = "d".repeat(32);
const EMOJI = "e".repeat(32);
const CJK = "f".repeat(32);
/** An account without posts, whose page a board shows. */
const PERSON = "1".repeat(32);
export const PERSON_HANDLE = "aurelia";
const ORGANISATION = "9".repeat(32);

const postId = (last: number) => `01${"0".repeat(63)}${last}`;
/** The post whose comments a board shows. */
export const DISCUSSED = postId(1);

const LONG_WORD = "Donaudampfschifffahrtsgesellschaftskapitänsmütze";
const HEBREW_TEXT = "שלום מהחוף. הים שקט היום, והאור מעל הנמל כמעט לבן.";
const ARABIC_TEXT = "صباح الخير من الميناء. البحر هادئ اليوم والضوء جميل.";
const ARTICLE = `${LONG_WORD}. ${"The harbour lay still, and nobody spoke. ".repeat(16)}`;

/**
 * A photo as flat shapes: a sun at the top left and a hill that rises to
 * the right, so a photo that is cropped, stretched or mirrored shows it.
 */
const drawing = (width: number, height: number, sky: string, hill: string) =>
  `data:image/svg+xml,${encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="0 0 ${width} ${height}">` +
      `<path fill="${sky}" d="M0 0h${width}v${height}H0z"/>` +
      `<path fill="${hill}" d="M0 ${height}V${height * 0.8}L${width} ${height * 0.4}V${height}zM${height * 0.1} ${height * 0.1}h${height * 0.15}v${height * 0.15}h-${height * 0.15}z"/></svg>`,
  )}`;

const PHOTOS = {
  light: { ratio: 4 / 5, sky: VERY_LIGHT, hill: "#F1EFE9" },
  dark: { ratio: 4 / 5, sky: VERY_DARK, hill: "#101010" },
  grey: { ratio: 1, sky: "#8A8A86", hill: "#92918D" },
  panorama: { ratio: PANORAMA, sky: "#9DB7C9", hill: "#4E6650" },
  screenshot: { ratio: SCREENSHOT, sky: "#FFFFFF", hill: "#D9D9D9" },
} as const;
export type PhotoName = keyof typeof PHOTOS;

export function uriOf(name: PhotoName): string {
  const { ratio, sky, hill } = PHOTOS[name];
  return drawing(Math.round(1000 * ratio), 1000, sky, hill);
}

/** The photo in a post, framed as it is, or in a story, whose frame is 9 by 16. */
export function photoOf(name: PhotoName, ratio: number = PHOTOS[name].ratio): PostImage {
  return photo(name, ratio, `A photo, ${name}.`);
}

/** A recording of sound without a cover, whose title is a long name. */
const SOUND: PostRecording = {
  ...{ medium: "sound", original: "sound", title: LONG_RTL_NAME, altText: "", picture: null },
  ...{ ratio: 1, seconds: 3725, removed: false, open: "" },
};

const comment = (id: string, writer: string, text: string): PostComment => ({
  ...{ id, writer, text, language: "en", cameBackAt: null, receivedAt: NOW - 3600 },
});

const own = (
  id: string,
  state: OwnComment["state"],
  reason: OwnComment["reason"] = null,
  appeal: OwnComment["appeal"] = null,
): OwnComment => ({ id, text: `${LONG_WORD}, ${id}.`, state, reason, appeal });

const story = (account: string, ago: number): Story => ({
  ...{ id: `story-${account}`, account, content: { kind: "text", text: HEBREW_TEXT } },
  ...{ language: null, paidPartnership: false, cameBackAt: null, mentioned: null },
  ...{ publishedAt: NOW - ago, expiresAt: NOW - ago + 86400 },
});

/** An account API over that content, as somebody sees it who follows everybody in it. */
export function worstCase(): AccountApi {
  const { api } = memoryApi({
    time: NOW,
    profiles: new Map([
      [OWN, profileOf(OWN, "quill", "Quill")],
      [LONG, profileOf(LONG, "aurelia.quellenberg.wintersonn", LONG_NAME)],
      [
        PERSON,
        {
          ...profileOf(PERSON, PERSON_HANDLE, LONG_NAME),
          bio: `${LONG_WORD}\n${HEBREW_TEXT}`,
          title: "Kapitänin der Donaudampfschifffahrtsgesellschaft",
          links: ["https://example.com/", `https://example.com/${"path/".repeat(12)}`],
          legal_notice: "Example Street 1, Example Town",
        },
      ],
      [HEBREW, { ...profileOf(HEBREW, "noa", HEBREW_NAME), picture: "dark" }],
      [ARABIC, profileOf(ARABIC, "nour", LONG_RTL_NAME)],
      [EMOJI, { ...profileOf(EMOJI, "leaf", EMOJI_NAME), picture: "light" }],
      [CJK, profileOf(CJK, "hanako", CJK_NAME)],
    ]),
    cameBack: new Map([[PERSON, NOW]]),
    following: [LONG, HEBREW, ARABIC, EMOJI, CJK],
    stories: new Map(
      [LONG, HEBREW, ARABIC, EMOJI, CJK].map((account, i) => [account, [story(account, 60 * i)]]),
    ),
    images: new Map(
      (["light", "dark", "grey", "panorama", "screenshot"] as const).map((name) => {
        const { width = 1, height = 1 } = photoOf(name).hints ?? {};
        const image = { uri: uriOf(name), width, height, bytes: 1, release: () => undefined };
        return [name, { kind: "shown", image, hintsFit: true }];
      }),
    ),
    posts: new Map([
      [
        LONG,
        [
          textPost(DISCUSSED, LONG, LONG_WORD, NOW - 60),
          {
            ...imagePost(
              postId(2),
              LONG,
              [photoOf("panorama"), HEBREW_TEXT, photoOf("screenshot"), { kind: "unsupported" }],
              NOW - 120,
            ),
            paidPartnership: true,
            cameBackAt: NOW,
            paidBy: { id: ORGANISATION, name: LONG_NAME },
          },
        ],
      ],
      [HEBREW, [textPost(postId(3), HEBREW, HEBREW_TEXT, NOW - 180)]],
      [ARABIC, [textPost(postId(4), ARABIC, `${ARABIC_TEXT} `.repeat(3), NOW - 240)]],
      [
        EMOJI,
        [
          imagePost(
            postId(5),
            EMOJI,
            [photoOf("light"), { kind: "recording", recording: SOUND }],
            NOW - 300,
          ),
        ],
      ],
      [
        CJK,
        [
          textPost(postId(6), CJK, ARTICLE, NOW - 360),
          { id: postId(7), kind: "unverified", author: CJK },
        ],
      ],
    ]),
    likes: new Map([[postId(3), [OWN]]]),
    comments: new Map([
      [
        DISCUSSED,
        [
          comment("k1", HEBREW, HEBREW_TEXT),
          { ...comment("k2", ARABIC, "The name is long, the comment is not."), cameBackAt: NOW },
          comment("k3", EMOJI, `A word without end: ${"a".repeat(120)}`),
        ],
      ],
    ]),
    pinnedComments: new Set(["k1"]),
    ownComments: new Map([
      [DISCUSSED, [own("waits", "waiting"), own("came back", "rephrase", "mockery")]],
    ]),
  });
  return {
    ...api,
    readPicture: async ({ id }) =>
      id === "light" || id === "dark"
        ? { uri: uriOf(id), width: 384, height: 384, bytes: 1, release: () => undefined }
        : null,
  };
}
