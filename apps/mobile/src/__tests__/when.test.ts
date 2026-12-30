import { MESSAGES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { dayOf } from "../i18n/when";

it("says today of what a clock ahead of this one made after midnight", () => {
  const intl = createIntl({ locale: "en", messages: MESSAGES.en });
  const midnight = new Date(2026, 11, 31).getTime();
  expect(dayOf(midnight / 1000 + 60, intl, midnight - 60_000)).toBe(MESSAGES.en["when.today"]);
  expect(dayOf(midnight / 1000 - 60, intl, midnight + 60_000)).toBe(MESSAGES.en["when.yesterday"]);
});
