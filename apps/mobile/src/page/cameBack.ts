import type { IntlShape } from "react-intl";
import { type Advertised, advertisingOf } from "./advertising";

/**
 * Something that an account signed. `cameBackAt` is the day the account got a
 * new key by email, in seconds since the Unix epoch, for the 90 days in which
 * everybody who reads it is told, or `null`. Nobody can prove that it is still
 * the same person (docs/protocol/directory.md, section 8.8).
 */
export type Signed = { readonly cameBackAt: number | null };

/** The line that says so beside what the account published, or null. Its page says it in full. */
export function cameBackLine({ cameBackAt }: Signed, intl: IntlShape): string | null {
  if (cameBackAt === null) return null;
  return intl.formatMessage({ id: "cameBack.line" }, { date: new Date(cameBackAt * 1000) });
}

/** All that a reader has to know before a story, for its name and its announcement, or null. */
export function marksOf(story: Advertised & Signed, intl: IntlShape): string | null {
  const marks = [advertisingOf(story, intl), cameBackLine(story, intl)];
  return marks.filter((mark) => mark !== null).join(". ") || null;
}
