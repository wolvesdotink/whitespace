import { MESSAGES } from "@whitespace/i18n";
import { createIntl } from "react-intl";
import { formatLampTime, formatWattHours, monthlyWattHours } from "../costs/electricity";

const intlOf = (locale: "en" | "de") => createIntl({ locale, messages: MESSAGES[locale] });
const PER_TB = { low: 1000, high: 10_000 };

it.each([
  // 250 MB over six days, 3.4 GB and 2 TB kept for one.
  ["en", 86_400n * 1_500_000_000n, 6, "0.25 to 2.5 Wh", "3 to 30 minutes"],
  ["en", 86_400n * 3_400_000_000n, 1, "3.4 to 34 Wh", "41 minutes to 6.8 hours"],
  ["de", 86_400n * 3_400_000_000n, 1, "3,4 bis 34 Wh", "41 Minuten bis 6,8 Stunden"],
  ["en", 86_400n * 5_000_000_000n, 1, "5 to 50 Wh", "1 to 10 hours"],
  ["en", 86_400n * 2_000_000_000_000n, 1, "2 to 20 kWh", "400 to 4,000 hours"],
] as const)(
  "says in %s what %s byte-seconds over %s days take: %s",
  (locale, kept, days, takes, lamp) => {
    const wattHours = monthlyWattHours(kept, days, PER_TB);
    const intl = intlOf(locale);
    expect(formatWattHours(intl, wattHours).replaceAll("\u00a0", " ")).toBe(takes);
    expect(formatLampTime(intl, wattHours)).toBe(lamp);
  },
);

it("says one number where the range is too narrow for two", () => {
  const intl = intlOf("en");
  const narrow = { low: 5010, high: 5040 };
  expect(formatWattHours(intl, narrow).replaceAll("\u00a0", " ")).toBe("5 kWh");
  expect(formatLampTime(intl, narrow)).toBe("1,000 hours");
});
