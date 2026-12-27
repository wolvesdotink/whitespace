// The directory of people who are open to work together
// (crates/modules/collaborations/README.md, "The directory"). It is the one
// place where somebody learns something about another person's followers, a
// band, so only these screens name it (src/__tests__/no-counts.test.ts).

import type { components } from "@whitespace/api-client";
import type { MessageId } from "@whitespace/i18n";
import { languageName } from "../compose/rules";
import type { Topic } from "../topics/topics";

/** What a person says of themselves there. */
export type DirectoryWords = components["schemas"]["DirectoryWords"];
/** Somebody else's entry. */
export type DirectoryPerson = components["schemas"]["DirectoryPerson"];
/** The own entry, or none, and the band that others read there or would read. */
export type OwnDirectoryEntry = components["schemas"]["OwnDirectoryEntry"];
type FollowerBand = components["schemas"]["FollowerBand"];

/** Whom the list shows. `null` takes everybody. */
export type Wanted = {
  readonly topic: Topic | null;
  readonly language: string | null;
  readonly work: "paid" | "unpaid" | null;
  readonly band: FollowerBand | null;
};

export const TOPICS_MOST = 3;
export const LANGUAGES_MOST = 5;

/** Each band, the lowest first. */
export const BAND_NAMES = {
  under_1000: "collaborations.directory.band.under_1000",
  from_1000: "collaborations.directory.band.from_1000",
  from_10000: "collaborations.directory.band.from_10000",
  from_100000: "collaborations.directory.band.from_100000",
  from_1000000: "collaborations.directory.band.from_1000000",
} as const satisfies Record<FollowerBand, MessageId>;

export const BANDS = [
  "under_1000",
  "from_1000",
  "from_10000",
  "from_100000",
  "from_1000000",
] as const satisfies readonly FollowerBand[];

export const WORK = ["paid", "unpaid", "both"] as const satisfies readonly DirectoryWords["work"][];

/**
 * The languages the app offers beside those of the device: the official ones
 * of the European Union, and others that many people there speak.
 */
const LANGUAGES =
  "bg cs da de el en es et fi fr ga hr hu it lt lv mt nl pl pt ro sk sl sv ar bs fa is ku no ru sq sr tr uk zh".split(
    " ",
  );

/**
 * The name of a language, or `null` for a code that names none. The hub takes
 * any two or three letters, so the app never shows a code: it could be a word
 * that nobody can report.
 */
export function namedLanguage(code: string, locale: string): string | null {
  const name = languageName(code, locale);
  return name.toLowerCase() === code.toLowerCase() ? null : name;
}

/** `first` and the languages of the list that have a name, each once, by name. */
export function offeredLanguages(first: readonly string[], locale: string) {
  const named = [...new Set([...first, ...LANGUAGES])].flatMap((code) => {
    const name = namedLanguage(code, locale);
    return name === null ? [] : [{ code, name }];
  });
  return named.sort((a, b) => a.name.localeCompare(b.name, locale));
}
