// What the public page and the admin app both read out of the transparency
// numbers (docs/protocol/moderation.md, section 9).

/** The kinds that name a category, a rule or a reason after a prefix. */
const NAMED =
  /^(illegal|guideline|(?:removed|topic_removed|area_removed|warned)_guideline|rephrase|held|content|not_removed)_(.+)$/;

/** A tally's kinds, the largest first, each apart from the category, rule or reason it names. */
export function kindsOf(kinds: Readonly<Record<string, number>>) {
  const sorted = Object.entries(kinds).sort(([, a], [, b]) => b - a);
  return sorted.map(([id, number]) => {
    const [, kind = id, what = ""] = NAMED.exec(id) ?? [];
    return { id, kind, what, number };
  });
}

/** The name of the country `code` in the language `locale`, or the code where the engine cannot name it. */
export function countryName(code: string, locale: string): string {
  try {
    return new Intl.DisplayNames([locale], { type: "region" }).of(code) ?? code;
  } catch {
    return code;
  }
}

const SECONDS = { minutes: 60, hours: 3_600, days: 86_400 };

/** A time as people say it, rounded up: whoever says "within" it stays right. */
export function roundedTime(seconds: number) {
  const unit = seconds <= 3_600 ? "minutes" : seconds <= 172_800 ? "hours" : "days";
  return { unit, number: Math.max(1, Math.ceil(seconds / SECONDS[unit])) };
}
