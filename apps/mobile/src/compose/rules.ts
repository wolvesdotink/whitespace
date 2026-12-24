// The length rules of a post's text, of a comment's and of the explanation
// of a complaint or a report, which the app shows before it signs. The
// client core and the hub check every rule again and have the last word
// (posts protocol, section 9; comments protocol, section 8; moderation
// protocol, sections 1 and 8.1).

import { graphemes } from "@whitespace/ui";
import { TITLE_MAX } from "../recordings/prepare";
import { constructText } from "../session/controller";

/** The most grapheme clusters the text blocks of a post may hold together (section 9.5). */
export const POST_MAX = 5000;

/** Below how many clusters left the composer says how much room is left. */
export const ROOM_SHOWN_BELOW = 500;

export type Room =
  /** Nothing to say yet: the text is empty after construction. */
  | { readonly kind: "empty" }
  /** Plenty of room: the composer says nothing. */
  | { readonly kind: "plenty" }
  | { readonly kind: "left"; readonly left: number }
  | { readonly kind: "over"; readonly over: number };

/** The most grapheme clusters the alt text of one image may hold (section 9.5). */
export const ALT_MAX = 1500;

/** The most grapheme clusters a comment may hold (comments protocol section 8). */
export const COMMENT_MAX = 2000;

/** The most grapheme clusters the words over a story's picture may hold (stories protocol section 7.5). */
export const WORDS_MAX = 120;

export const GROUP_NAME_MAX = 50;

/** How much room a comment's text leaves, counted as for a post, after construction. */
export function commentRoomOf(text: string): Room {
  return roomIn(text, COMMENT_MAX);
}

/** How much room the name of a group leaves (messaging protocol section 9.7). */
export function groupNameRoomOf(text: string): Room {
  return roomIn(text, GROUP_NAME_MAX);
}

/** How much room the text leaves, counted as the hub counts it, after construction. */
export function roomOf(text: string): Room {
  return roomIn(text, POST_MAX);
}

/** How much room an image's alt text leaves, counted as for the text, after construction. */
export function altRoomOf(text: string): Room {
  return roomIn(text, ALT_MAX);
}

/** How much room the words over a story's picture leave, counted as for the text, after construction. */
export function wordsRoomOf(text: string): Room {
  return roomIn(text, WORDS_MAX);
}

/** How much room the title of a sound leaves, counted as for the text, after construction. */
export function titleRoomOf(text: string): Room {
  return roomIn(text, TITLE_MAX);
}

/**
 * The most characters a complaint's explanation may hold (moderation
 * protocol section 8.1), and a report's, which takes the same rule
 * (section 1).
 */
export const COMPLAINT_MAX = 2000;

/**
 * How much room a complaint's or a report's explanation leaves, counted
 * as the hub counts it: Unicode code points of the text as typed, with no
 * construction, and empty when it is only white space.
 */
export function complaintRoomOf(text: string): Room {
  return text.trim() === "" ? { kind: "empty" } : roomFor([...text].length, COMPLAINT_MAX);
}

function roomIn(text: string, max: number): Room {
  const constructed = constructText(text);
  if (constructed === "") return { kind: "empty" };
  return roomFor(graphemes(constructed).length, max);
}

function roomFor(used: number, max: number): Room {
  if (used > max) return { kind: "over", over: used - max };
  if (max - used >= ROOM_SHOWN_BELOW) return { kind: "plenty" };
  return { kind: "left", left: max - used };
}

/**
 * The language tags the composer offers: the language of each of the
 * device's preferred locales, in their order, each once. Only plain
 * language subtags, which are well-formed language tags by RFC 5646.
 */
export function deviceLanguages(tags: readonly string[]): string[] {
  const languages: string[] = [];
  for (const tag of tags) {
    const language = tag.split(/[-_]/)[0]?.toLowerCase() ?? "";
    if (/^[a-z]{2,3}$/.test(language) && !languages.includes(language)) languages.push(language);
  }
  return languages;
}

/** The name of a language in the language `locale`, or its tag where the engine cannot name it. */
export function languageName(tag: string, locale: string): string {
  try {
    return new Intl.DisplayNames([locale], { type: "language" }).of(tag) ?? tag;
  } catch {
    return tag;
  }
}
