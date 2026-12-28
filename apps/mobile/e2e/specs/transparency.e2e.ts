// The page of the transparency numbers, with two published years in place of
// the hub's answer: the hub publishes a year only once it is over.

import { expect, test } from "../fixtures";
import { expectWelcome, openApp } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

const tally = (total: number | null, kinds: Record<string, number> = {}, median?: number) => ({
  total,
  kinds,
  median_seconds: median ?? null,
});

const NUMBERS = {
  reports: tally(1210, { guideline_spam: 1204, illegal_child_sexual_abuse: 6 }),
  decisions: tally(743, { no_action: 700, removed_guideline_spam: 43 }, 10_800),
  measures: tally(null),
  complaints: tally(50),
  complaint_decisions: tally(0),
  appeals: tally(40, { comment: 40 }),
  appeal_decisions: tally(40, { stands: 30, reversed: 10 }, 176_400),
  reviewer: tally(91_840, { published: 91_200, rephrase_demeaning_language: 640 }),
  orders: tally(6, { terrorist: 1, content_hate: 4, information: 1 }),
  order_countries: tally(6, { DE: 5, FR: 1 }),
  order_effects: tally(5, { removed: 4, not_removed_unclear: 1 }, 2_400),
  order_answers: tally(2),
  orders_ended: tally(0),
  content_back: tally(0),
  crime_reports: tally(1),
  reviewer_counted_from: "2027-01-01",
  not_counted: ["trusted_flaggers"],
};
const YEARS = [2028, 2027].map((year) => ({ year, published_at: 1_862_640_000, numbers: NUMBERS }));

test("a stranger reads what was reported and decided in a year", async ({ page, shoot }) => {
  const sent = recordHubRequests(page);
  await page.route("**/moderation/transparency", (route) =>
    route.fulfill({ json: { years: YEARS } }),
  );
  await openApp(page, "/");
  await expectWelcome(page);
  await page.getByRole("link", { name: text("transparency.title") }).click();
  await expect(page).toHaveURL("/transparency-report");
  await expect(page).toHaveTitle(text("transparency.title"));
  await expect(page.getByRole("heading", { name: "The year 2028", level: 2 })).toBeVisible();
  await expect(page.getByRole("listitem").first()).toHaveText(/^Spam .*1,204$/);
  expect(sent.filter(({ path }) => path.startsWith("/moderation"))).toEqual([
    { method: "GET", path: "/moderation/transparency", signed: false },
  ]);
  await expectNoHorizontalOverflow(page, "transparency");
  await shoot(page, "transparency");
  await walkScreen(page, "transparency");
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `transparency (${scheme})`);
  }
});
