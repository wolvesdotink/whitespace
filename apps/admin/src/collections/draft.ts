// A collection for Explore as the form builds it: the body sent, the
// confirmation question, and what the hub's answer means. The hub's rules
// own what a collection may hold. The app checks the blank fields, the time
// and the number of posts, for which the hub has no answer of its own.

import type { ApiError, components } from "@whitespace/api-client";
import type { PostBlock } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { type Format, type Sent, sentWith } from "../moderation/decision";
import { timeIn, timeText } from "../moderation/order";
import { plain } from "../moderation/words";

export type KeptCollection = components["schemas"]["KeptCollection"];
export type NewCollection = components["schemas"]["NewCollection"];

/** The texts of a collection, in the order of the form. */
export const TEXTS = ["titleEn", "titleDe", "sentenceEn", "sentenceDe"] as const;

/** What the curator has made of a collection so far. */
export interface Draft extends Readonly<Record<(typeof TEXTS)[number], string>> {
  readonly id: string;
  /** The version read, 0 for a new one. */
  readonly version: number;
  /** The end as typed, on this device's clock. */
  readonly end: string;
  /** The end the hub keeps, whose seconds `end` does not show. */
  readonly keptEnd: number | null;
  /** The posts in their order, as hex ids. */
  readonly posts: readonly string[];
}

/** A new collection, under an id drawn at random. */
export function newDraft(): Draft {
  return {
    id: crypto.randomUUID().replaceAll("-", ""),
    version: 0,
    titleEn: "",
    titleDe: "",
    sentenceEn: "",
    sentenceDe: "",
    end: "",
    keptEnd: null,
    posts: [],
  };
}

/** The draft that changes `kept`. */
export function draftOf(kept: KeptCollection): Draft {
  return {
    id: kept.id,
    version: kept.version,
    titleEn: kept.title.en,
    titleDe: kept.title.de,
    sentenceEn: kept.sentence.en,
    sentenceDe: kept.sentence.de,
    end: timeText(kept.ends_at),
    keptEnd: kept.ends_at,
    posts: kept.posts.map(({ post_id }) => post_id),
  };
}

export type Field = (typeof TEXTS)[number] | "end" | "posts";

/** What stands at a field: a sentence and its values. */
export type Errors = Partial<
  Record<Field, readonly [AdminMessageId, Readonly<Record<string, number>>?]>
>;

const FEWEST = 3;
const MOST = 20;

/** The body for `draft`, or what is wrong with it. */
export function bodyOf(draft: Draft): { readonly body: NewCollection } | { errors: Errors } {
  const { version, keptEnd, posts } = draft;
  const errors: { -readonly [F in Field]?: Errors[F] } = {};
  for (const field of TEXTS) {
    if (draft[field].trim() === "") errors[field] = ["collections.error.blank"];
  }
  const same = keptEnd !== null && draft.end.trim() === timeText(keptEnd);
  const ends_at = same ? keptEnd : timeIn(draft.end);
  if (ends_at === null) errors.end = ["collections.error.end"];
  if (posts.length < FEWEST || posts.length > MOST) errors.posts = ["collections.error.count"];
  if (ends_at === null || Object.keys(errors).length > 0) return { errors };
  const title = { en: draft.titleEn, de: draft.titleDe };
  const sentence = { en: draft.sentenceEn, de: draft.sentenceDe };
  return { body: { version, title, sentence, ends_at, posts: [...posts] } };
}

/** The question before the collection goes to its readers. */
export function questionOf(t: Format, { version, title, ends_at, posts }: NewCollection): string {
  return t(version === 0 ? "collections.question_open" : "collections.question_change", {
    title: plain(title.en),
    count: posts.length,
    end: timeText(ends_at),
  });
}

/** `posts` with the one at `place` one place up or down. */
export function moved(posts: readonly string[], place: number, by: -1 | 1): readonly string[] {
  const [post, other] = [posts[place], posts[place + by]];
  if (post === undefined || other === undefined) return posts;
  return posts.map((id, at) => (at === place ? other : at === place + by ? post : id));
}

const AT_A_POST = [
  ["post_not_found", "collections.error.post_gone"],
  ["post_unfit", "collections.error.post_unfit"],
  ["same_account", "collections.error.same_account"],
] as const;

/**
 * The refusals of the whole collection. Each says that the hub did not take what was sent last. After
 * a lost answer it may still have taken the try before, so none says that nothing was saved.
 */
const WHOLE = [
  ["invalid_words", "collections.error.words"],
  ["collection_changed", "collections.error.changed"],
  ["collection_ended", "collections.error.ended"],
  ["collection_not_found", "collections.error.not_kept"],
  ["too_many_collections", "collections.error.too_many"],
] as const;

/** What the hub's answer to a collection means. */
export function sentOf(error: ApiError): Sent<Errors> {
  return sentWith<Errors>(error, (problem) => {
    if (problem.is("invalid_end")) {
      return { kind: "field", field: { end: ["collections.error.end"] } };
    }
    const { block } = problem.read();
    const atPost = AT_A_POST.find(([code]) => problem.is(code));
    if (atPost !== undefined && block !== null) {
      return { kind: "field", field: { posts: [atPost[1], { place: block + 1 }] } };
    }
    const whole = WHOLE.find(([code]) => problem.is(code));
    return whole === undefined ? null : { kind: "refused", refusal: whole[1], certain: true };
  });
}

/** The first words of a post, by which a curator knows it in the list, or `null` for one without. */
export function firstWords(blocks: readonly PostBlock[]): string | null {
  const words = blocks.map(({ text, altText }) => (text ?? altText ?? "").trim());
  const first = words.find((text) => text !== "");
  if (first === undefined) return null;
  const line = [...plain(first).replace(/\s+/g, " ")];
  return line.length <= 60 ? line.join("") : `${line.slice(0, 60).join("")}…`;
}
