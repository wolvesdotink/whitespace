// The read of the platform's costs: what the request carries, and what the
// app makes of each answer of the hub.

import { CATEGORY_NAMES, costReader, KIND_NAMES, parseCostPage } from "../costs/months";
import { costFetch, EMPTY_LEDGER, november, page, plainMonth, STATED } from "../testing/costs";

const HUB = "https://hub.example";

const RATE = { rate_basis_points: 1000, ceiling_basis_points: 1000, reserve_months: 6 };

describe("the request for the platform's costs", () => {
  it("names no reader: no signature, no cookie, no account, nothing but the month to start before", async () => {
    const { fetch, seen } = costFetch((url) => ({
      status: 200,
      body: url.searchParams.has("before")
        ? page([plainMonth("2026-10", "1")])
        : page([november()], "2026-11"),
    }));
    const read = costReader(HUB, fetch);
    expect((await read(null)).ok).toBe(true);
    expect((await read("2026-11")).ok).toBe(true);
    expect(seen.map((request) => request.url)).toEqual([
      `${HUB}/costs/months`,
      `${HUB}/costs/months?before=2026-11`,
    ]);
    for (const { init } of seen) {
      expect(init.method).toBe("GET");
      expect(init.body).toBeUndefined();
      // The browser sends cookies with credentials other than "omit".
      expect(init.credentials).toBe("omit");
      const headers = new Headers(init.headers);
      expect([...headers.keys()].sort()).toEqual(["accept"]);
      expect(headers.has("whitespace-signature")).toBe(false);
    }
  });
});

describe("a fresh read of the platform's costs", () => {
  const serve = () => costFetch(() => ({ status: 200, body: page([november()]) }));

  it("goes past the caches on the way, with the same address and headers", async () => {
    const { fetch, seen } = serve();
    const read = costReader(HUB, fetch);
    expect((await read(null)).ok).toBe(true);
    expect((await read(null, true)).ok).toBe(true);
    expect(seen.map(({ init }) => init.cache)).toEqual([undefined, "no-cache"]);
    expect(seen.map(({ url }) => url)).toEqual([`${HUB}/costs/months`, `${HUB}/costs/months`]);
    for (const { init } of seen) {
      expect([...new Headers(init.headers).keys()]).toEqual(["accept"]);
      expect(init.credentials).toBe("omit");
    }
  });
});

describe("an answer of the hub", () => {
  const NO_MONTHS = { months: [], next: null, commission: null, hosting: null, prices: null };

  it("turns into months whose numbers are the hub's own", async () => {
    const { fetch } = costFetch(() => ({ status: 200, body: page([november()], "2026-11") }));
    const answer = await costReader(HUB, fetch)(null);
    if (!answer.ok) throw new Error("the read failed");
    const { ledger, months, next } = answer.value;
    expect(ledger).toBe("open");
    expect(next).toBe("2026-11");
    const [month] = months;
    const eur = (minor: bigint) => ({ minor, currency: "EUR", digits: 2 });
    expect(month).toEqual({
      id: "2026-11",
      month: { year: 2026, month: 11 },
      cost: eur(538240n),
      categories: [
        { category: "infrastructure", amount: eur(16240n) },
        { category: "comment_review", amount: eur(22000n) },
        { category: "salaries", amount: eur(500000n) },
      ],
      entered: [
        {
          category: "infrastructure",
          kind: "cost",
          on: { year: 2026, month: 12, day: 1 },
          amount: eur(18240n),
          entries: 1,
        },
        {
          category: "comment_review",
          kind: "cost",
          on: { year: 2026, month: 12, day: 1 },
          amount: eur(22000n),
          entries: 1,
        },
        {
          category: "salaries",
          kind: "cost",
          on: { year: 2026, month: 12, day: 1 },
          amount: eur(500000n),
          entries: 1,
        },
        {
          category: "infrastructure",
          kind: "correction",
          on: { year: 2026, month: 12, day: 3 },
          amount: eur(-2000n),
          entries: 1,
        },
      ],
      lastEnteredOn: { year: 2026, month: 12, day: 3 },
      accounts: {
        atClose: 1200,
        countedOn: { year: 2026, month: 12, day: 1 },
        perAccount: eur(449n),
        nodeShare: null,
      },
      payments: null,
    });
  });

  it("reads every category and kind the page has a name for", () => {
    const categories = Object.keys(CATEGORY_NAMES);
    const kinds = Object.keys(KIND_NAMES);
    // An untyped copy, so the test lists the names the page has, not the API's.
    const month = JSON.parse(JSON.stringify(plainMonth("2026-10", "1")));
    month.categories = categories.map((category) => ({ category, amount_minor: "0" }));
    month.entered = kinds.flatMap((kind) =>
      categories.map((category) => ({
        category,
        kind,
        entered_on: "2026-11-01",
        amount_minor: "0",
        entries: 1,
      })),
    );
    const parsed = parseCostPage(page([month]));
    expect(parsed?.months[0]?.categories.map((row) => row.category)).toEqual(categories);
    expect(parsed?.months[0]?.entered.map((row) => row.kind)).toEqual(
      kinds.flatMap((kind) => categories.map(() => kind)),
    );
  });

  it("keeps an amount past 2^53 exact", () => {
    const month = { ...plainMonth("2026-10", "9007199254740993") };
    const parsed = parseCostPage(page([month]));
    expect(parsed?.months[0]?.cost.minor).toBe(9_007_199_254_740_993n);
  });

  it("says the ledger is empty when the hub serves no currency", () => {
    expect(parseCostPage(EMPTY_LEDGER)).toEqual({ ledger: "empty", ...NO_MONTHS });
  });

  it("says the ledger is open when it has a currency but no finished month", () => {
    expect(parseCostPage(page([]))).toEqual({ ledger: "open", ...NO_MONTHS });
  });

  it("reads what the operator states: the provider of an empty ledger too, and prices to their last digit", () => {
    const { hosting } = STATED;
    const runs = { provider: "Example Hosting", energyStatement: "https://hosting.example/energy" };
    expect(parseCostPage({ ...EMPTY_LEDGER, hosting })?.hosting).toEqual(runs);
    const eur = (minor: bigint, digits: number) => ({ minor, currency: "EUR", digits });
    expect(parseCostPage({ ...page([]), ...STATED })).toMatchObject({
      hosting: runs,
      prices: { storedGbMonth: eur(44n, 3), servedGb: eur(10n, 2), digits: 2 },
    });
  });

  it("keeps a month the hub did not close without accounts, and one with none", () => {
    expect(parseCostPage(page([plainMonth("2026-10", "100")]))?.months[0]?.accounts).toBeNull();
    const none = {
      ...november(),
      accounts_at_close: 0,
      cost_per_account_minor: null,
    };
    expect(parseCostPage(page([none]))?.months[0]?.accounts).toEqual({
      atClose: 0,
      countedOn: { year: 2026, month: 12, day: 1 },
      perAccount: null,
      nodeShare: null,
    });
  });

  it.each([
    ["an amount with a point", { ...november(), total_cost_minor: "5382.40" }],
    ["an amount as a number", { ...november(), total_cost_minor: "5e5" }],
    ["an amount with a leading zero", { ...november(), total_cost_minor: "0538240" }],
    ["a month that does not exist", { ...november(), month: "2026-13" }],
    ["a day that does not exist", { ...november(), last_entered_on: "2026-02-30" }],
    [
      "a category the app does not know",
      { ...november(), categories: [{ category: "yachts", amount_minor: "1" }] },
    ],
    [
      "a kind the app does not know",
      {
        ...november(),
        entered: [
          {
            category: "other",
            kind: "refund",
            entered_on: "2026-12-01",
            amount_minor: "1",
            entries: 1,
          },
        ],
      },
    ],
    [
      "a sum of no entries",
      {
        ...november(),
        entered: [
          {
            category: "other",
            kind: "cost",
            entered_on: "2026-12-01",
            amount_minor: "1",
            entries: 0,
          },
        ],
      },
    ],
    ["an amount as a JSON number", { ...november(), total_cost_minor: 538240 }],
    [
      "an amount of a category as a JSON number",
      { ...november(), categories: [{ category: "other", amount_minor: 538240 }] },
    ],
    [
      "a commission as a JSON number",
      { ...november(), payments: { commission_minor: 120000, difference_minor: "1" } },
    ],
    ["accounts without a day", { ...november(), accounts_counted_on: null }],
    ["accounts that are no whole number", { ...november(), accounts_at_close: 1.5 }],
    [
      "a cost per account without accounts",
      { ...plainMonth("2026-10", "1"), cost_per_account_minor: "1" },
    ],
    ["accounts without a cost per account", { ...november(), cost_per_account_minor: null }],
    [
      "a share of accounts that is no whole number",
      { ...november(), node_share_basis_points: 1.5 },
    ],
    ["no accounts with a cost per account", { ...november(), accounts_at_close: 0 }],
  ])("refuses %s", (_, month) => {
    // An untyped copy stands for a hub that breaks its own API, which the types forbid.
    const wire = JSON.parse(JSON.stringify(page([november()])));
    wire.months = [month];
    expect(parseCostPage(wire)).toBeNull();
  });

  it.each([
    ["months without a currency", { ...EMPTY_LEDGER, months: [november()] }],
    ["a currency without digits", { ...page([]), currency_digits: null }],
    ["a currency that is no code", { ...page([]), currency: "euro" }],
    ["more digits than any currency has", { ...page([]), currency_digits: 5 }],
    [
      "a statement at an address that is not https",
      { ...page([]), hosting: { ...STATED.hosting, energy_statement: "javascript:alert(1)" } },
    ],
    ["a price with an exponent", { ...page([]), prices: { ...STATED.prices, served_gb: "1e3" } }],
    ["a next page that is no month", page([november()], "November")],
    ["a next page of an empty ledger", { ...EMPTY_LEDGER, next_before: "2026-11" }],
  ])("refuses %s", (_, wire) => {
    expect(parseCostPage(wire)).toBeNull();
  });

  it.each([
    ["a month twice", page([plainMonth("2026-10", "1"), plainMonth("2026-10", "1")])],
    ["months oldest first", page([plainMonth("2026-09", "1"), plainMonth("2026-10", "1")])],
    ["a next page after the page's last month", page([november()], "2026-12")],
    [
      "a next page that is not the page's last month",
      page([november(), plainMonth("2026-10", "1")], "2026-11"),
    ],
    ["a next page of a page without months", page([], "2026-11")],
  ])("refuses %s", (_, wire) => {
    expect(parseCostPage(wire)).toBeNull();
  });

  it("reads a next page only when its months lie before the month it was asked for", () => {
    const earlier = page([plainMonth("2026-10", "1"), plainMonth("2025-12", "1")]);
    expect(parseCostPage(earlier, "2026-11")?.months.map((month) => month.id)).toEqual([
      "2026-10",
      "2025-12",
    ]);
    expect(parseCostPage(page([november()]), "2026-11")).toBeNull();
    expect(parseCostPage(page([plainMonth("2026-12", "1")]), "2026-11")).toBeNull();
  });

  it.each([
    ["an answer that is a list", []],
    ["months that are no list", { ...page([]), months: {} }],
    ["a month that is no object", { ...page([]), months: [null] }],
    ["categories that are no list", { ...page([]), months: [{ ...november(), categories: null }] }],
    ["entries that are no list", { ...page([]), months: [{ ...november(), entered: "none" }] }],
    [
      "a category row that is no object",
      { ...page([]), months: [{ ...november(), categories: [7] }] },
    ],
    [
      "a next rate without its day",
      { ...page([]), commission: { ...RATE, next: { quarter: "2026-10" } } },
    ],
    ["an entry that is no object", { ...page([]), months: [{ ...november(), entered: [null] }] }],
  ])("refuses %s without throwing", (_, body) => {
    // An untyped copy stands for a hub that breaks its own API, which the types forbid.
    expect(parseCostPage(JSON.parse(JSON.stringify(body)))).toBeNull();
  });

  it("is an answer this version cannot read when it does not parse", async () => {
    const { fetch } = costFetch(() => ({ status: 200, body: { ...page([]), currency: "euro" } }));
    expect(await costReader(HUB, fetch)(null)).toEqual({
      ok: false,
      problem: { kind: "costs_unreadable" },
    });
  });

  it.each([
    ["an HTML page", "text/html", "<html><body>Bad gateway</body></html>"],
    ["JSON that does not parse", "application/json", "<html>"],
  ])(
    "is a problem of Whitespace when a 200 carries %s, as a proxy may send",
    async (_, type, body) => {
      const fetch = async () =>
        new Response(body, { status: 200, headers: { "Content-Type": type } });
      expect(await costReader(HUB, fetch)(null)).toEqual({
        ok: false,
        problem: { kind: "server" },
      });
    },
  );
});

describe("a read that fails", () => {
  it.each([
    ["without a connection", () => "offline" as const, { kind: "unreachable" }],
    [
      "with a server error",
      () => ({ status: 503, body: { type: "about:blank", status: 503, code: "unavailable" } }),
      { kind: "server" },
    ],
    [
      "with a refusal of the query",
      () => ({ status: 400, body: { type: "about:blank", status: 400, code: "invalid_month" } }),
      { kind: "refused" },
    ],
  ])("%s says so", async (_, answer, problem) => {
    const { fetch } = costFetch(answer);
    expect(await costReader(HUB, fetch)(null)).toEqual({ ok: false, problem });
  });

  it("at the rate limit says when to try again", async () => {
    const { fetch } = costFetch(() => ({
      status: 429,
      body: { type: "about:blank", status: 429, code: "rate_limited" },
      headers: { "Retry-After": "120" },
    }));
    const answer = await costReader(HUB, fetch)(null);
    expect(answer.ok).toBe(false);
    if (answer.ok) return;
    expect(answer.problem.kind).toBe("rate_limited");
    expect(answer.problem.kind === "rate_limited" && answer.problem.retryAt).toEqual(
      expect.any(Number),
    );
  });
});
