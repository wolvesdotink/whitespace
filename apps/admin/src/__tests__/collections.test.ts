import { ApiNetworkError, ApiProblem } from "@whitespace/api-client";
import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import {
  bodyOf,
  type Draft,
  draftOf,
  type KeptCollection,
  moved,
  newDraft,
  questionOf,
  sentOf,
} from "../collections/draft";
import type { Format } from "../moderation/decision";
import { timeText } from "../moderation/order";

const intl = createIntl({ locale: "en", messages: ADMIN_MESSAGES.en });
const t: Format = (id, values) => intl.formatMessage({ id }, values);

const posts = ["01", "02", "03"].map((byte) => byte.repeat(33));
const kept: KeptCollection = {
  id: "0a".repeat(16),
  version: 4,
  title: { en: "Quiet water", de: "Stilles Wasser" },
  sentence: { en: "Lakes at dawn.", de: "Seen am Morgen." },
  started_at: 1_790_000_000,
  ends_at: 1_790_600_017,
  ended: false,
  changed_by: "0b".repeat(16),
  posts: posts.map((post_id) => ({ post_id, shown: true })),
};
const problem = (code: string, status: number, block: number | null = null) => {
  const none = { type: "about:blank", title: null, detail: null, instance: null, objects: null };
  return new ApiProblem(status, { ...none, pointer: null, code, block }, {}, new Headers());
};

test("a collection opened and left as it was goes back as the hub gave it, to the second of its end", () => {
  const { version, title, sentence, ends_at } = kept;
  expect(bodyOf(draftOf(kept))).toEqual({ body: { version, title, sentence, ends_at, posts } });
  const later: Draft = { ...draftOf(kept), end: timeText(1_790_700_000) };
  expect(bodyOf(later)).toMatchObject({ body: { ends_at: 1_790_700_000 } });
});

test("an empty form says at each part what is missing, and sends nothing", () => {
  const blank = ["collections.error.blank"];
  expect(bodyOf(newDraft())).toEqual({
    errors: {
      titleEn: blank,
      titleDe: blank,
      sentenceEn: blank,
      sentenceDe: blank,
      end: ["collections.error.end"],
      posts: ["collections.error.count"],
    },
  });
  const many = Array.from({ length: 21 }, (_, at) => `${at}`);
  const errors = { posts: ["collections.error.count"] };
  for (const wrong of [posts.slice(1), many]) {
    expect(bodyOf({ ...draftOf(kept), posts: wrong })).toEqual({ errors });
  }
});

test("a post moves one place, and the first stays first", () => {
  const [a = "", b = "", c = ""] = posts;
  expect(moved(posts, 1, -1)).toEqual([b, a, c]);
  expect(moved(posts, 1, 1)).toEqual([a, c, b]);
  expect(moved(posts, 0, -1)).toEqual(posts);
});

test("the question names the title, the posts and the end, and says whether it opens or changes", () => {
  const { version, title, sentence, ends_at } = kept;
  const body = { version, title, sentence, ends_at, posts };
  const what = `“Quiet water” with 3 posts until ${timeText(ends_at)}?`;
  expect(questionOf(t, body)).toContain(`Show ${what}`);
  expect(questionOf(t, { ...body, version: 0 })).toContain(`Open ${what}`);
});

test.each([
  [
    "a post that went",
    problem("post_not_found", 404, 1),
    { kind: "field", field: { posts: ["collections.error.post_gone", { place: 2 }] } },
  ],
  [
    "a second post of an account",
    problem("same_account", 422, 2),
    { kind: "field", field: { posts: ["collections.error.same_account", { place: 3 }] } },
  ],
  [
    "a post no collection takes",
    problem("post_unfit", 422, 0),
    { kind: "field", field: { posts: ["collections.error.post_unfit", { place: 1 }] } },
  ],
  [
    "an end",
    problem("invalid_end", 422),
    { kind: "field", field: { end: ["collections.error.end"] } },
  ],
  [
    "another curator's change",
    problem("collection_changed", 409),
    { kind: "refused", refusal: "collections.error.changed", certain: true },
  ],
  ["no answer", new ApiNetworkError(false), { kind: "lost" }],
] as const)("the hub's answer about %s shows where it belongs", (_, error, expected) => {
  expect(sentOf(error)).toEqual(expected);
});
