// The public cost page against a hub whose ledger holds 14 months, a month
// between them that nobody entered, a correction and an amount of nine
// digits: reached from the welcome screen and from the account screen, by
// its address, in English and German. It reads the hub without the
// account, also while one is signed in, and no amount breaks across lines.

import type { Locator, Page } from "@playwright/test";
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

/** The correction of October 2025, exactly as the language's formatting writes it. */
const CORRECTION = { en: "-€20.00", de: "-20,00\u00a0€" };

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
 * Fails unless every amount on the page is whole and seen: one line high,
 * so its sign, digits and currency stay together, inside the content box of
 * its panel at the width the page has now, and not transparent. Returns
 * how many amounts it measured, which is every amount on the page: it waits
 * until the list has laid out each one, as just after the viewport changed.
 */
async function expectAmountsWhole(page: Page, screen: string): Promise<number> {
  const amounts = page.getByTestId("cost-amount");
  const measure = () =>
    amounts.evaluateAll((elements) =>
      elements.map((element) => {
        const text = element.textContent ?? "";
        const box = element.getBoundingClientRect();
        const line = Number.parseFloat(getComputedStyle(element).lineHeight);
        const panel = element.closest('[data-testid^="cost-month-"]');
        if (panel === null) return `${text}: outside every month`;
        if (element.getClientRects().length === 0) return `${text}: not laid out`;
        for (let node: Element | null = element; node !== panel; node = node.parentElement) {
          if (node === null || getComputedStyle(node).opacity === "0") return `${text}: not seen`;
        }
        if (!(box.height > 0 && box.height < 1.5 * line)) {
          return `${text}: ${box.height} high, a line is ${line}`;
        }
        const outer = panel.getBoundingClientRect();
        const style = getComputedStyle(panel);
        const left = outer.left + Number.parseFloat(style.paddingLeft);
        const right = outer.right - Number.parseFloat(style.paddingRight);
        if (box.left < left - 0.5 || box.right > right + 0.5) {
          return `${text}: ${box.left} to ${box.right}, the panel's column ${left} to ${right}`;
        }
        return "whole";
      }),
    );
  let measured: string[] = [];
  await expect
    .poll(
      async () => {
        measured = await measure();
        return measured.filter((finding) => finding !== "whole");
      },
      { message: `amounts not whole on ${screen}` },
    )
    .toEqual([]);
  expect(measured.length, `amounts on ${screen}`).toBeGreaterThan(0);
  return measured.length;
}

/**
 * Fails unless every amount set smaller than body type, the size of a row's
 * name, fills at least 85 percent of the line it stands on, a row or a
 * month's heading: set from one measurement in body type, an amount comes
 * out up to about 13 percent smaller than the largest size that fits
 * (87.9 percent of its line at the least, measured over English and German
 * and four currencies at 240 and 180 wide). Returns how many amounts are
 * set smaller. Call it once `expectAmountsWhole` passed, when every amount
 * shows its last step.
 */
async function expectScaledAmountsFill(page: Page, screen: string): Promise<number> {
  const body = await fontSize(page.getByTestId("cost-name").first());
  const scaled = await page.getByTestId("cost-amount").evaluateAll(
    (elements, body) =>
      elements.flatMap((element) => {
        if (Number.parseFloat(getComputedStyle(element).fontSize) >= body) return [];
        // The amount's own box, which neither shrinks nor wraps, and the line it ends.
        const box = element.parentElement;
        const line = box?.parentElement;
        if (box === null || line === null || line === undefined) {
          return [{ text: element.textContent ?? "", share: 0 }];
        }
        const share = box.getBoundingClientRect().width / line.getBoundingClientRect().width;
        return [{ text: element.textContent ?? "", share }];
      }),
    body,
  );
  expect(
    scaled.filter(({ share }) => share < 0.85),
    `amounts set smaller than they need on ${screen}`,
  ).toEqual([]);
  return scaled.length;
}

/** The fixture's screenshots of the screen in light and dark. */
type Shoot = (page: Page, name: string) => Promise<void>;

/**
 * Screenshots the cost page once every amount on it is whole and seen. An
 * amount is unseen until its first fit, and a month the list mounted last,
 * as `scrollUntil` does, may not have fitted its amounts yet.
 */
async function shootCosts(page: Page, shoot: Shoot, name: string): Promise<void> {
  await expectAmountsWhole(page, name);
  await shoot(page, name);
}

/** The font size of `locator`'s element, in pixels. */
const fontSize = (locator: Locator) =>
  locator.evaluate((element) => Number.parseFloat(getComputedStyle(element).fontSize));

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
  await expect(page.getByTestId("cost-hosting").getByRole("link")).toHaveAttribute(
    "href",
    "https://hosting.example/energy",
  );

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
  await shootCosts(page, shoot, "costs");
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
  await shootCosts(page, shoot, "costs with a month open");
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
  await shootCosts(page, shoot, "costs signed in");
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
    if (page.viewportSize()?.width === 360) {
      await expectAmountsWhole(page, "costs in German at 360");
      // 200 percent zoom of 360: September's nine-digit total, 1.239.940,29 €,
      // goes below its month in body type and stays inside the panel.
      await page.setViewportSize({ width: 180, height: 780 });
      const september = month(page, "2025-09");
      await expect(
        september.getByRole("heading", { level: 2, name: "September 2025 1.239.940,29 €" }),
      ).toBeVisible();
      await expectAmountsWhole(page, "costs in German at 180");
      // In body type, as large as a row's name, not set smaller.
      const total = september.getByRole("heading", { level: 2 }).getByTestId("cost-amount");
      expect(await fontSize(total), "September's total at 180").toBe(
        await fontSize(september.getByTestId("cost-name").first()),
      );
      await expectNoHorizontalOverflow(page, "costs in German at 180");
      await scrollUntil(page, "2024-08");
      await shootCosts(page, shoot, "costs at 180");
      await page.setViewportSize({ width: 360, height: 780 });
    }
    await scrollUntil(page, "2024-08");
    await shootCosts(page, shoot, "costs");
  });
});

test("every amount is whole and inside its panel at 360 wide and at 180, where the name keeps its line", async ({
  page,
  shoot,
}) => {
  await openApp(page, "/platform-costs");
  const october = month(page, "2025-10");
  await october
    .getByRole("button", { name: text("costs.showEnteredName", { month: "October 2025" }) })
    .click();
  await expect(page.getByTestId("cost-entered-2025-10")).toBeVisible();
  await expectAmountsWhole(page, "costs with a month open at 360");

  // 200 percent zoom of 360: the nine digits move below their name, at the
  // row's end, and the name keeps the row's width.
  await page.setViewportSize({ width: 180, height: 780 });
  const row = month(page, "2025-09").getByRole("listitem").filter({ hasText: "Other costs" });
  await expect(row.getByTestId("cost-amount")).toHaveText("€1,234,567.89");
  await expectAmountsWhole(page, "costs at 180");
  await expectNoHorizontalOverflow(page, "costs at 180");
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
  await shootCosts(page, shoot, "costs at 180");
});

test("the refresh button asks the hub itself, past the copy the browser keeps for an hour", async ({
  page,
}) => {
  // Chromium's own network events say whether its cache answered a request,
  // and which headers went out; the second kind may come before the first.
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Network.enable");
  const reads = new Map<string, { cached: boolean; answered: boolean }>();
  const sent = new Map<string, Record<string, unknown>>();
  cdp.on("Network.requestWillBeSent", ({ requestId, request }) => {
    if (new URL(request.url).pathname !== "/costs/months") return;
    reads.set(requestId, { cached: false, answered: false });
  });
  cdp.on("Network.requestWillBeSentExtraInfo", ({ requestId, headers }) => {
    sent.set(requestId, headers);
  });
  cdp.on("Network.requestServedFromCache", ({ requestId }) => {
    const read = reads.get(requestId);
    if (read !== undefined) read.cached = true;
  });
  cdp.on("Network.responseReceived", ({ requestId, response }) => {
    const read = reads.get(requestId);
    if (read === undefined) return;
    read.answered = true;
    if (response.fromDiskCache || response.fromPrefetchCache) read.cached = true;
  });
  const answered = () =>
    [...reads.entries()]
      .filter(([, read]) => read.answered)
      .map(([id, read]) => {
        const headers = Object.entries(sent.get(id) ?? {});
        const control = headers.find(([name]) => name.toLowerCase() === "cache-control");
        return { ...read, cacheControl: control?.[1] ?? null };
      });

  await openApp(page, "/platform-costs");
  await expect(month(page, "2025-10")).toBeVisible();
  await expect.poll(() => answered().length).toBe(1);
  await page.getByRole("button", { name: text("costs.refresh") }).click();
  await expect.poll(() => answered().length).toBe(2);
  const [, refresh] = answered();
  expect(refresh).toEqual({ cacheControl: "max-age=0", cached: false, answered: true });
  await expect(month(page, "2025-10")).toBeVisible();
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
  const november = month(page, "2026-11");
  await expect(
    november.getByText("1,200 accounts when the month closed, counted on 1 December 2026."),
  ).toBeVisible();
  // The cost per account is an amount of its own, measured as every other.
  await expect(november.getByText(text("costs.perAccount"), { exact: true })).toBeVisible();
  await expect(november.getByTestId("cost-amount")).toHaveText([
    "€5,382.40",
    "€162.40",
    "€220.00",
    "€5,000.00",
    "€4.49",
  ]);
  expect(await expectAmountsWhole(page, "costs with accounts at close")).toBe(5);
  await shoot(page, "costs with accounts at close");
});

/**
 * An answer of nine-digit amounts in `currency`, standing in for a hub with
 * such a ledger: November 2026 with a positive total, a correction and a
 * cost per account of nine digits, and October 2026 with a total of 18
 * digits, wider than the column at 180 wide even in body type.
 */
function largeAnswer(currency: "EUR" | "CHF") {
  const entry = (category: string, kind: string, amount: string) => ({
    category,
    kind,
    entered_on: "2026-12-01",
    amount_minor: amount,
    entries: 1,
  });
  return JSON.stringify({
    currency,
    currency_digits: 2,
    next_before: null,
    months: [
      {
        month: "2026-11",
        total_cost_minor: "123456789",
        categories: [
          { category: "infrastructure", amount_minor: "100000000" },
          { category: "salaries", amount_minor: "23456789" },
        ],
        entered: [
          entry("infrastructure", "cost", "223456789"),
          entry("salaries", "cost", "23456789"),
          entry("infrastructure", "correction", "-123456789"),
        ],
        last_entered_on: "2026-12-01",
        accounts_at_close: 3,
        accounts_counted_on: "2026-12-01",
        cost_per_account_minor: "41152263",
      },
      {
        month: "2026-10",
        total_cost_minor: "922337203685477580",
        categories: [{ category: "other", amount_minor: "922337203685477580" }],
        entered: [entry("other", "cost", "922337203685477580")],
        last_entered_on: "2026-11-02",
        accounts_at_close: null,
        accounts_counted_on: null,
        cost_per_account_minor: null,
      },
    ],
  });
}

/**
 * Opens the page over `largeAnswer` in euros and in francs, with every
 * month open, and checks every amount at 360 and at 180 wide: 7 amounts in
 * November and 3 in October. The total of 18 digits is set smaller at 180.
 */
async function expectLargeAmountsWhole(
  page: Page,
  locale: "en" | "de",
  shoot: Shoot,
): Promise<void> {
  for (const currency of ["EUR", "CHF"] as const) {
    await page.unrouteAll();
    await page.route(
      (url) => url.pathname === "/costs/months",
      (route) => route.fulfill({ contentType: "application/json", body: largeAnswer(currency) }),
    );
    await page.setViewportSize({ width: 360, height: 780 });
    await openApp(page, "/platform-costs");
    for (const [id, name] of [
      ["2026-11", "November 2026"],
      ["2026-10", locale === "en" ? "October 2026" : "Oktober 2026"],
    ] as const) {
      await month(page, id)
        .getByRole("button", { name: text("costs.showEnteredName", { month: name }, locale) })
        .click();
      await expect(page.getByTestId(`cost-entered-${id}`)).toBeVisible();
    }
    for (const width of [360, 180]) {
      await page.setViewportSize({ width, height: 780 });
      const screen = `${currency} in ${locale} at ${width}`;
      expect(await expectAmountsWhole(page, screen)).toBe(10);
      await expectNoHorizontalOverflow(page, screen);
      await shoot(page, `large amounts in ${currency} at ${width}`);
    }
    // At 180 the total of 18 digits is wider than the column even in body
    // type: it is set smaller, and stays whole.
    const total = month(page, "2026-10")
      .getByRole("heading", { level: 2 })
      .getByTestId("cost-amount");
    await expect(total).toHaveText(
      locale === "en"
        ? `${currency === "EUR" ? "€" : "CHF\u00a0"}9,223,372,036,854,775.80`
        : `9.223.372.036.854.775,80\u00a0${currency === "EUR" ? "€" : "CHF"}`,
    );
    expect(await fontSize(total), `the total of 18 digits in ${currency} at 180`).toBeLessThan(
      await fontSize(month(page, "2026-10").getByTestId("cost-name").first()),
    );
    // At least the total, its category and its entry, each of 18 digits.
    expect(
      await expectScaledAmountsFill(page, `${currency} in ${locale} at 180`),
    ).toBeGreaterThanOrEqual(3);
  }
}

test("every amount of nine digits and more is whole and inside its panel, in euros and francs, at 360 and 180", async ({
  page,
  shoot,
}) => {
  await expectLargeAmountsWhole(page, "en", shoot);
});

test.describe("large amounts in German", () => {
  test.use({ locale: "de-DE" });

  test("every amount of nine digits and more is whole and inside its panel, in euros and francs, at 360 and 180", async ({
    page,
    shoot,
  }) => {
    await expectLargeAmountsWhole(page, "de", shoot);
  });
});

test.describe("a refresh in German", () => {
  test.use({ locale: "de-DE" });

  test("an amount the refresh widens is fitted again and stays whole at 180", async ({ page }) => {
    // One month, its total also its only category, as each answer of the
    // hub has it.
    let answer = { currency: "CHF", minor: "123456789" };
    await page.route(
      (url) => url.pathname === "/costs/months",
      (route) =>
        route.fulfill({
          contentType: "application/json",
          body: JSON.stringify({
            currency: answer.currency,
            currency_digits: 2,
            next_before: null,
            months: [
              {
                month: "2026-11",
                total_cost_minor: answer.minor,
                categories: [{ category: "other", amount_minor: answer.minor }],
                entered: [],
                last_entered_on: "2026-12-01",
                accounts_at_close: null,
                accounts_counted_on: null,
                cost_per_account_minor: null,
              },
            ],
          }),
        }),
    );
    await page.setViewportSize({ width: 180, height: 780 });
    await openApp(page, "/platform-costs");
    const amounts = month(page, "2026-11").getByTestId("cost-amount");
    for (const [currency, minor, shown] of [
      ["CHF", "123456789", "1.234.567,89\u00a0CHF"],
      ["CHF", "1234567890", "12.345.678,90\u00a0CHF"],
      ["EUR", "1234567890123", "12.345.678.901,23\u00a0€"],
      ["EUR", "922337203685477580", "9.223.372.036.854.775,80\u00a0€"],
    ] as const) {
      if (minor !== answer.minor) {
        answer = { currency, minor };
        await page.getByRole("button", { name: text("costs.refresh", undefined, "de") }).click();
      }
      await expect(amounts).toHaveText([shown, shown]);
      expect(await expectAmountsWhole(page, `${shown} at 180`)).toBe(2);
      // Both amounts of the month are set smaller than body type at every step.
      expect(await expectScaledAmountsFill(page, `${shown} at 180`)).toBe(2);
    }
  });
});

test.describe("amounts in francs in German at 180", () => {
  test.use({ locale: "de-DE" });

  test("no frame shows an amount cut: unseen until it fits, on load, on opening a month and on a refresh", async ({
    page,
  }) => {
    // Every frame, from requestAnimationFrame: each amount that is seen,
    // with no box up to its line at opacity 0, must lie inside that line,
    // its row or its month's heading.
    await page.addInitScript(() => {
      const cut: string[] = [];
      const seen: number[] = [];
      const record = () => {
        let shown = 0;
        for (const element of document.querySelectorAll('[data-testid="cost-amount"]')) {
          const line = element.parentElement?.parentElement;
          if (line === null || line === undefined) continue;
          let hidden = false;
          for (let node: Element | null = element; node !== line; node = node.parentElement) {
            if (node === null || getComputedStyle(node).opacity === "0") hidden = true;
            if (node === null || hidden) break;
          }
          if (hidden) continue;
          shown += 1;
          const box = element.getBoundingClientRect();
          const bounds = line.getBoundingClientRect();
          if (box.left < bounds.left - 0.5 || box.right > bounds.right + 0.5) {
            cut.push(
              `${element.textContent}: ${box.left} to ${box.right}, its line ${bounds.left} to ${bounds.right}`,
            );
          }
        }
        seen.push(shown);
        requestAnimationFrame(record);
      };
      requestAnimationFrame(record);
      Object.assign(window, { cutAmounts: cut, seenAmounts: seen });
    });
    const recorded = () =>
      page.evaluate(() => {
        const list = (name: string): unknown[] => {
          const value: unknown = Reflect.get(window, name);
          return Array.isArray(value) ? value : [];
        };
        return {
          cut: list("cutAmounts").map(String),
          seen: list("seenAmounts").map(Number),
        };
      });

    // The answer of nine-digit amounts in francs, and on a refresh every
    // amount below 18 digits ten times as large, so each of them is fitted
    // again.
    let answer = largeAnswer("CHF");
    await page.route(
      (url) => url.pathname === "/costs/months",
      (route) => route.fulfill({ contentType: "application/json", body: answer }),
    );
    await page.setViewportSize({ width: 180, height: 780 });
    await openApp(page, "/platform-costs");
    // November: its total, two categories and the cost per account; October: its total and one category.
    expect(await expectAmountsWhole(page, "francs at 180 on load")).toBe(6);
    expect((await recorded()).cut, "amounts cut on load").toEqual([]);

    await month(page, "2026-11")
      .getByRole("button", {
        name: text("costs.showEnteredName", { month: "November 2026" }, "de"),
      })
      .click();
    // And November's three entries.
    expect(await expectAmountsWhole(page, "francs at 180 with a month open")).toBe(9);
    expect((await recorded()).cut, "amounts cut on opening a month").toEqual([]);

    answer = largeAnswer("CHF").replace(/"(-?\d{1,12})"/g, '"$10"');
    await page.getByRole("button", { name: text("costs.refresh", undefined, "de") }).click();
    await expect(
      month(page, "2026-11").getByRole("heading", { level: 2 }).getByTestId("cost-amount"),
    ).toHaveText("12.345.678,90\u00a0CHF");
    expect(await expectAmountsWhole(page, "francs at 180 after a refresh")).toBe(9);

    const { cut, seen } = await recorded();
    expect(cut, "amounts cut on a refresh").toEqual([]);
    // The recorder ran and saw the amounts.
    expect(Math.max(0, ...seen)).toBe(9);
  });
});
