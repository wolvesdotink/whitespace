// The public cost page against a hub whose ledger holds 14 months, a month
// between them that nobody entered, a correction and an amount of nine
// digits: reached from the welcome screen and from the account screen, by
// its address, in English and German. It reads the hub without the
// account, also while one is signed in, and no amount breaks across lines.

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
  // Nine digits, beside the name of the category with the shortest name.
  {
    id: "2025-09-other",
    month: "2025-09",
    category: "other",
    amount: "1234567.89",
    currency: "EUR",
  },
];

/** The correction of October 2025, as the app writes it: a word joiner holds the sign to the rest. */
const CORRECTION = { en: "-\u2060€20.00", de: "-\u206020,00\u00a0€" };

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

/**
 * Scrolls the list to its end, where it reads the next page by itself, until
 * the month `id` is there. A click on "Show earlier months" would race that
 * read: the button leaves the page once the list pressed it. So would a
 * screenshot of the full height with a page still to read: it grows the
 * viewport to the list's end, and the list grows again.
 */
async function scrollUntil(page: Page, id: string): Promise<void> {
  const list = await page.getByTestId("costs-timeline").boundingBox();
  if (list === null) throw new Error("the list is not drawn");
  await page.mouse.move(list.x + list.width / 2, list.y + list.height / 2);
  await expect(async () => {
    await page.mouse.wheel(0, 20_000);
    await expect(month(page, id)).toBeAttached({ timeout: 1_000 });
  }).toPass();
}

/**
 * Fails unless every amount on the page is one line high: its sign, digits
 * and currency stay together, at the width the page has now.
 */
async function expectAmountsOnOneLine(page: Page, screen: string): Promise<void> {
  const amounts = page.getByTestId("cost-amount");
  expect(await amounts.count()).toBeGreaterThan(0);
  // Only amounts the list draws: a row it holds but has not laid out yet,
  // as just after the viewport changed, has no box to measure.
  const broken = () =>
    amounts.evaluateAll((elements) =>
      elements
        .filter((element) => element.getClientRects().length > 0)
        .map((element) => {
          const height = element.getBoundingClientRect().height;
          const line = Number.parseFloat(getComputedStyle(element).lineHeight);
          return { text: element.textContent ?? "", height, line };
        })
        .filter(({ height, line }) => !(height > 0 && height < 1.5 * line)),
    );
  await expect.poll(broken, { message: `amounts on more than one line on ${screen}` }).toEqual([]);
}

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

  // The next page, read when the list scrolls to its end: the two oldest
  // months, and no further page. A person's press of "Show earlier months"
  // is claimed by costs-screen.test.tsx ("reads the next page with the
  // month the hub named").
  await scrollUntil(page, "2024-08");
  await expect(page.getByRole("button", { name: text("costs.loadMore") })).toHaveCount(0);
  await expectNoHorizontalOverflow(page, "costs");
  await shoot(page, "costs");
  await walkScreen(page, "costs");
  await axe(page, "costs");

  // Opened, a month shows what was entered per day, the correction a row of
  // its own.
  const show = october.getByRole("button", {
    name: text("costs.showEnteredName", { month: "October 2025" }),
  });
  await expect(show).toHaveAttribute("aria-expanded", "false");
  await expect(show).toHaveText(text("costs.showEntered"));
  await show.click();
  const entered = page.getByTestId("cost-entered-2025-10");
  await expect(entered).toBeVisible();
  await expect(entered.getByText("Correction, 1 entry")).toBeVisible();
  await expect(entered.getByText(CORRECTION.en, { exact: true })).toBeVisible();
  await expect(
    october.getByRole("button", { name: text("costs.hideEnteredName", { month: "October 2025" }) }),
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
  // Every page read before the screenshot, which would otherwise grow the
  // viewport to the list's end, where the list reads the next page meanwhile.
  await scrollUntil(page, "2024-08");
  await shoot(page, "costs signed in");
  expect(costReads(sent)).toEqual([
    "GET /costs/months unsigned",
    "GET /costs/months?before=2024-10 unsigned",
  ]);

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
      .getByRole("button", { name: text("costs.showEnteredName", { month: "Oktober 2025" }, de) })
      .click();
    await expect(
      page.getByTestId("cost-entered-2025-10").getByText(CORRECTION.de, { exact: true }),
    ).toBeVisible();
    await expectNoHorizontalOverflow(page, "costs");
    if (page.viewportSize()?.width === 360) await expectAmountsOnOneLine(page, "costs in German");
    await scrollUntil(page, "2024-08");
    await shoot(page, "costs");
  });
});

test("no amount breaks across lines at 360 wide, nor at 180, where the name keeps its line", async ({
  page,
  shoot,
}) => {
  await openApp(page, "/platform-costs");
  const october = month(page, "2025-10");
  await october
    .getByRole("button", { name: text("costs.showEnteredName", { month: "October 2025" }) })
    .click();
  await expect(page.getByTestId("cost-entered-2025-10")).toBeVisible();
  await expectAmountsOnOneLine(page, "costs with a month open at 360");

  // 200 percent zoom of 360: the nine digits move below their name, at the
  // row's end, and the name keeps the row's width.
  await page.setViewportSize({ width: 180, height: 780 });
  const row = month(page, "2025-09").getByRole("listitem").filter({ hasText: "Other costs" });
  await expect(row.getByTestId("cost-amount")).toHaveText("€1,234,567.89");
  await expectAmountsOnOneLine(page, "costs at 180");
  const [name, amount, box] = await Promise.all([
    row.getByTestId("cost-name").boundingBox(),
    row.getByTestId("cost-amount").boundingBox(),
    row.boundingBox(),
  ]);
  if (name === null || amount === null || box === null) throw new Error("the row is not drawn");
  expect(name.width).toBeGreaterThan(box.width / 2);
  expect(amount.y).toBeGreaterThanOrEqual(name.y + name.height);
  expect(amount.x + amount.width).toBeCloseTo(box.x + box.width, 0);
  await scrollUntil(page, "2024-08");
  await shoot(page, "costs at 180");
});

test("a month whose accounts the hub counted names them as accounts at close @desktop", async ({
  page,
  shoot,
}) => {
  // The test hub closes no month: it starts before the test creates any
  // account, so a month closed at its start would count none. This answer
  // stands in for a hub that closed November 2026, as the costs module's
  // README shows it.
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
              month: "2026-11",
              total_cost_minor: "538240",
              categories: [
                { category: "infrastructure", amount_minor: "16240" },
                { category: "comment_review", amount_minor: "22000" },
                { category: "salaries", amount_minor: "500000" },
              ],
              entered: [
                {
                  category: "infrastructure",
                  kind: "cost",
                  entered_on: "2026-12-01",
                  amount_minor: "18240",
                  entries: 1,
                },
                {
                  category: "comment_review",
                  kind: "cost",
                  entered_on: "2026-12-01",
                  amount_minor: "22000",
                  entries: 1,
                },
                {
                  category: "salaries",
                  kind: "cost",
                  entered_on: "2026-12-01",
                  amount_minor: "500000",
                  entries: 1,
                },
                {
                  category: "infrastructure",
                  kind: "correction",
                  entered_on: "2026-12-03",
                  amount_minor: "-2000",
                  entries: 1,
                },
              ],
              last_entered_on: "2026-12-03",
              accounts_at_close: 1200,
              accounts_counted_on: "2026-12-01",
              cost_per_account_minor: "449",
            },
          ],
        }),
      }),
  );
  await openApp(page, "/platform-costs");
  await expect(
    month(page, "2026-11").getByText(
      "1,200 accounts when the month closed, counted on December 1, 2026: €4.49 per account.",
    ),
  ).toBeVisible();
  await shoot(page, "costs with accounts at close");
});
