// The public cost page against a hub whose ledger holds 14 closed months,
// a month between them that nobody entered, and a correction: reached from
// the welcome screen and from the account screen, by its address, in
// English and German. It reads the hub without the account, also while one
// is signed in.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { openAccount, openApp, openProfile, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { type HubRequest, recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

/** August 2024 to October 2025 without February 2025: 14 months. */
const MONTHS = [
  "2024-08",
  "2024-09",
  "2024-10",
  "2024-11",
  "2024-12",
  "2025-01",
  "2025-03",
  "2025-04",
  "2025-05",
  "2025-06",
  "2025-07",
  "2025-08",
  "2025-09",
  "2025-10",
];

const ENTRIES = [
  ...MONTHS.flatMap((month, index) => [
    {
      id: `${month}-servers`,
      month,
      category: "infrastructure",
      amount: `${140 + index}.40`,
      currency: "EUR",
    },
    {
      id: `${month}-review`,
      month,
      category: "comment_review",
      amount: "220.00",
      currency: "EUR",
    },
    { id: `${month}-salaries`, month, category: "salaries", amount: "5000.00", currency: "EUR" },
  ]),
  { id: "2025-10-credit", corrects: "2025-10-servers", amount: "-20.00", currency: "EUR" },
];

test.use({
  hubEnv: { WS_TEST_HUB_COSTS: ENTRIES.map((entry) => JSON.stringify(entry)).join("\n") },
});

async function axe(page: Page, screen: string): Promise<void> {
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `${screen} (${scheme})`);
  }
  await showScheme(page, null);
}

const month = (page: Page, id: string) => page.getByTestId(`cost-month-${id}`);

/** The cost requests among `sent`, as method, path and whether signed. */
const costReads = (sent: readonly HubRequest[]) =>
  sent
    .filter(({ path }) => path.startsWith("/costs/"))
    .map(({ method, path, signed }) => `${method} ${path} ${signed ? "signed" : "unsigned"}`);

test("anyone reads the costs from the welcome screen, opens a month and loads earlier ones @desktop", async ({
  page,
  shoot,
}) => {
  const sent = recordHubRequests(page);
  await openApp(page);
  await page.getByRole("link", { name: text("costs.link") }).click();
  await expect(page).toHaveURL(/\/platform-costs$/);
  await expect(page.getByRole("heading", { name: text("costs.title"), level: 1 })).toBeVisible();
  await expect(page).toHaveTitle(text("costs.title"));

  // Newest first: October 2025 with its total, and the month nobody entered
  // named as left out.
  const october = month(page, "2025-10");
  await expect(
    october.getByRole("heading", { level: 2, name: "October 2025 €5,353.40" }),
  ).toBeVisible();
  await expect(page.getByText("No costs were entered for February 2025.")).toBeAttached();
  await expect(month(page, "2024-09")).toHaveCount(0);
  expect(costReads(sent)).toEqual(["GET /costs/months unsigned"]);

  // The next page, read on request before a screenshot scrolls to the end
  // of the list: the two oldest months, and no further page.
  await page.getByRole("button", { name: text("costs.loadMore") }).click();
  await expect(month(page, "2024-08")).toBeAttached();
  await expect(page.getByRole("button", { name: text("costs.loadMore") })).toHaveCount(0);
  await expectNoHorizontalOverflow(page, "costs");
  await shoot(page, "costs");
  await walkScreen(page, "costs");
  await axe(page, "costs");

  // Opened, a month shows what was entered per day, the correction a row of
  // its own.
  const show = october.getByRole("button", {
    name: text("costs.showEntered", { month: "October 2025" }),
  });
  await expect(show).toHaveAttribute("aria-expanded", "false");
  await show.click();
  const entered = page.getByTestId("cost-entered-2025-10");
  await expect(entered).toBeVisible();
  await expect(entered.getByText("Correction, 1 entry")).toBeVisible();
  await expect(entered.getByText("-€20.00")).toBeVisible();
  await expect(
    october.getByRole("button", { name: text("costs.hideEntered", { month: "October 2025" }) }),
  ).toHaveAttribute("aria-expanded", "true");
  await expectNoHorizontalOverflow(page, "costs with a month open");
  await shoot(page, "costs with a month open");
  await axe(page, "costs with a month open");

  expect(costReads(sent)).toEqual([
    "GET /costs/months unsigned",
    "GET /costs/months?before=2024-10 unsigned",
  ]);
});

test("a signed-in account reaches the costs from the account screen, and the read names no one", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openProfile(page);
  await openAccount(page);
  const sent = recordHubRequests(page);
  await page.getByRole("link", { name: text("costs.link") }).click();
  await expect(month(page, "2025-10")).toBeVisible();
  expect(costReads(sent)).toEqual(["GET /costs/months unsigned"]);
  // The screenshot scrolls to the end, where the list reads the next page.
  await shoot(page, "costs signed in");
  expect(costReads(sent).every((read) => read.endsWith(" unsigned"))).toBe(true);

  // Back on the account screen, which the page came from.
  await page.getByRole("button", { name: text("common.back") }).click();
  await expect(page.getByTestId("account")).toBeVisible();
});

test.describe("in German", () => {
  test.use({ locale: "de-DE" });

  test("the costs read in German from their address and fit 360 wide @desktop", async ({
    page,
    shoot,
  }) => {
    const de = "de" as const;
    await openApp(page, "/platform-costs");
    await expect(page.locator("html")).toHaveAttribute("lang", "de");
    await expect(
      page.getByRole("heading", { name: text("costs.title", undefined, de), level: 1 }),
    ).toBeVisible();
    const october = month(page, "2025-10");
    await expect(
      october.getByRole("heading", { level: 2, name: "Oktober 2025 5.353,40 €" }),
    ).toBeVisible();
    await october
      .getByRole("button", { name: text("costs.showEntered", { month: "Oktober 2025" }, de) })
      .click();
    await expect(page.getByTestId("cost-entered-2025-10").getByText("-20,00 €")).toBeVisible();
    await expectNoHorizontalOverflow(page, "costs");
    await shoot(page, "costs");
  });
});

test("a month whose accounts the hub counted names them as accounts at close @desktop", async ({
  page,
  shoot,
}) => {
  // The test hub closes no month, so this answer stands in for a hub that
  // did: one month, counted on the first day after it.
  await page.route(
    (url) => url.pathname === "/costs/months",
    (route) =>
      route.fulfill({
        contentType: "application/json",
        body: JSON.stringify({
          currency: "EUR",
          currency_digits: 2,
          next_before: null,
          months: [
            {
              month: "2025-10",
              total_cost_minor: "535340",
              categories: [
                { category: "infrastructure", amount_minor: "13340" },
                { category: "comment_review", amount_minor: "22000" },
                { category: "salaries", amount_minor: "500000" },
              ],
              entered: [
                {
                  category: "infrastructure",
                  kind: "cost",
                  entered_on: "2025-11-01",
                  amount_minor: "15340",
                  entries: 1,
                },
              ],
              last_entered_on: "2025-11-01",
              accounts_at_close: 1200,
              accounts_counted_on: "2025-11-01",
              cost_per_account_minor: "446",
            },
          ],
        }),
      }),
  );
  await openApp(page, "/platform-costs");
  await expect(
    month(page, "2025-10").getByText(
      "1,200 accounts when the month closed, counted on November 1, 2025: €4.46 per account.",
    ),
  ).toBeVisible();
  await shoot(page, "costs with accounts at close");
});
