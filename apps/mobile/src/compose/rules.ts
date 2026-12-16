// The length rule of a post's text, which the composer shows before it
// signs. The client core and the hub check every rule again and have the
// last word (posts protocol, section 9).

import { graphemes } from "@whitespace/ui";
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

/** How much room the text leaves, counted as the hub counts it, after construction. */
export function roomOf(text: string): Room {
  const constructed = constructText(text);
  if (constructed === "") return { kind: "empty" };
  const used = graphemes(constructed).length;
  if (used > POST_MAX) return { kind: "over", over: used - POST_MAX };
  if (POST_MAX - used >= ROOM_SHOWN_BELOW) return { kind: "plenty" };
  return { kind: "left", left: POST_MAX - used };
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
