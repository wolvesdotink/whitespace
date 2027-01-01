// The public cost page through the screen: what a reader sees of each
// month, of an empty ledger and of every failure, in English and German.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { Stack } from "expo-router";
import { act, fireEvent, renderRouter, screen, waitFor, within } from "expo-router/testing-library";
import { IntlProvider } from "react-intl";
import { Linking, Platform } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { CostsScreen } from "../costs/CostsScreen";
import { type CostPage, readCostPage } from "../costs/months";
import { CostStore } from "../costs/store";
import type { Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import {
  EMPTY_LEDGER,
  november,
  page,
  plainMonth,
  STATED,
  type WireMonth,
  type WireMonths,
} from "../testing/costs";
import { inSentence } from "../testing/fixtures";
import { PHONE } from "../testing/screens";

let mockOpen = false;
jest.mock("../node/open", () => ({
  get OWN_COMPUTER_OPEN() {
    return mockOpen;
  },
}));

beforeEach(() => {
  mockOpen = false;
});

const en = MESSAGES.en;
const de = MESSAGES.de;

/** Plain spaces for the narrow and no-break spaces of formatted amounts. */
const plain = (text: string) => text.replace(/[\u00a0\u202f]/g, " ");

/** What the hub answers: a page as it writes it, or a problem the read ends in. */
type Reply = WireMonths | Problem;

/**
 * Renders the page over a reader that answers each request with
 * `reply(before)` through the app's own parser. The reader of the hub, its
 * request and its problems are tested in costs-months.test.ts.
 */
async function renderCosts(
  reply: (before: string | null) => Reply | Promise<Reply>,
  locale: "en" | "de" = "en",
) {
  const seen: (string | null)[] = [];
  const store = new CostStore(async (before): Promise<Outcome<CostPage>> => {
    seen.push(before);
    const answer = await reply(before);
    if ("kind" in answer) return { ok: false, problem: answer };
    return readCostPage(answer, before);
  });
  await renderRouter(
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => (
        <SafeAreaProvider initialMetrics={PHONE}>
          <IntlProvider locale={locale} messages={MESSAGES[locale]}>
            <ThemeProvider scheme="light">
              <CostsScreen store={store} />
            </ThemeProvider>
          </IntlProvider>
        </SafeAreaProvider>
      ),
    },
    { initialUrl: "/" },
  );
  return { seen, store };
}

const serve = (body: WireMonths) => () => body;

/** The text of every element that matches, with plain spaces. */
const texts = (element: Parameters<typeof within>[0]) =>
  within(element)
    .queryAllByText(/./)
    .map((node) => {
      const { children }: { children?: unknown } = node.props;
      return plain(String(children));
    });

describe("a month on the cost page", () => {
  it("shows its total as a heading, its categories, and its accounts at close", async () => {
    await renderCosts(serve(page([november()])));
    const month = await screen.findByTestId("cost-month-2026-11");
    const heading = within(month).getByRole("heading", { name: /November 2026/ });
    expect(texts(heading)).toEqual(["November 2026", "€5,382.40"]);
    expect(texts(within(month).getByLabelText("Costs of November 2026 by category"))).toEqual([
      en["costs.category.infrastructure"],
      "€162.40",
      en["costs.category.commentReview"],
      "€220.00",
      en["costs.category.salaries"],
      "€5,000.00",
    ]);
    // The cost per account is an amount of its own, under the accounts it divides by.
    const shown = texts(month);
    const at = shown.indexOf("1,200 accounts when the month closed, counted on December 1, 2026.");
    expect(shown.slice(at, at + 4)).toEqual([
      "1,200 accounts when the month closed, counted on December 1, 2026.",
      en["costs.perAccount"],
      "€4.49",
      "Costs last entered on December 3, 2026",
    ]);
    expect(
      within(month)
        .getAllByTestId("cost-amount")
        .map((node) => {
          const { children }: { children?: unknown } = node.props;
          return plain(String(children));
        }),
    ).toContain("€4.49");
    // Closed, it shows no entries.
    expect(within(month).queryByTestId("cost-entered-2026-11")).toBeNull();
  });

  it("opens what was entered per day, with the correction on its own day", async () => {
    await renderCosts(serve(page([november()])));
    const month = await screen.findByTestId("cost-month-2026-11");
    const toggle = within(month).getByRole("button", { name: "Show entries for November 2026" });
    expect(toggle).toBeCollapsed();
    // Short words on screen, which the name a screen reader hears holds.
    expect(within(toggle).getByText(en["costs.showEntered"])).toBeOnTheScreen();
    await fireEvent.press(toggle);
    // The list draws a changed row on its next turn.
    const entered = await screen.findByTestId("cost-entered-2026-11");
    expect(texts(entered)).toEqual([
      en["costs.enteredIntro"],
      "Entered on December 1, 2026",
      en["costs.category.infrastructure"],
      "Cost, 1 entry",
      "€182.40",
      en["costs.category.commentReview"],
      "Cost, 1 entry",
      "€220.00",
      en["costs.category.salaries"],
      "Cost, 1 entry",
      "€5,000.00",
      "Entered on December 3, 2026",
      en["costs.category.infrastructure"],
      "Correction, 1 entry",
      "-€20.00",
    ]);
    const hide = screen.getByRole("button", { name: "Hide entries for November 2026" });
    expect(hide).toBeExpanded();
    expect(within(hide).getByText(en["costs.hideEntered"])).toBeOnTheScreen();
    await fireEvent.press(hide);
    await waitFor(() => expect(screen.queryByTestId("cost-entered-2026-11")).toBeNull());
  });

  it("says that a month nobody entered costs for is missing, not free", async () => {
    await renderCosts(
      serve(
        page([
          november(),
          plainMonth("2026-10", "100"),
          plainMonth("2026-06", "100"),
          plainMonth("2026-04", "100"),
        ]),
      ),
    );
    await screen.findByTestId("cost-month-2026-11");
    expect(screen.getByText(en["costs.months"])).toBeOnTheScreen();
    expect(
      screen.getByText("No costs were entered from July 2026 to September 2026."),
    ).toBeOnTheScreen();
    expect(screen.getByText("No costs were entered for May 2026.")).toBeOnTheScreen();
    expect(screen.queryByText(/No costs were entered for October/)).toBeNull();
  });

  it("says when the hub did not count the accounts of a month", async () => {
    await renderCosts(serve(page([plainMonth("2026-10", "100")])));
    const month = await screen.findByTestId("cost-month-2026-10");
    expect(within(month).getByText(en["costs.notCounted"])).toBeOnTheScreen();
    await fireEvent.press(within(month).getByRole("button", { name: /Show entries/ }));
    expect(await screen.findByText("Costs, 2 entries")).toBeOnTheScreen();
  });

  it("names what Whitespace does not record yet, and never as zero", async () => {
    await renderCosts(serve(page([november()])));
    await screen.findByTestId("cost-month-2026-11");
    expect(screen.getByText(en["costs.notYet"])).toBeOnTheScreen();
    // The one sentence is all: no row, and no amount of zero.
    expect(screen.queryAllByText(/revenue/i)).toHaveLength(1);
    expect(screen.queryByText(/(^|[^0-9.,])0\.00/)).toBeNull();
    // This answer has no field about payments, as one of an older hub.
    expect(screen.queryByTestId("cost-commission")).toBeNull();
    expect(screen.queryByText("Payments in November 2026")).toBeNull();
  });

  it("reads in German, with German amounts, months and days", async () => {
    await renderCosts(serve(page([november()])), "de");
    const month = await screen.findByTestId("cost-month-2026-11");
    expect(texts(within(month).getByRole("heading", { name: /November 2026/ }))).toEqual([
      "November 2026",
      "5.382,40 €",
    ]);
    const shown = texts(month);
    const at = shown.indexOf("1.200 Konten zum Monatsende, gezählt am 1. Dezember 2026.");
    expect(shown.slice(at, at + 3)).toEqual([
      "1.200 Konten zum Monatsende, gezählt am 1. Dezember 2026.",
      "Pro Konto",
      "4,49 €",
    ]);
    expect(screen.getByText(de["costs.title"])).toBeOnTheScreen();
    await fireEvent.press(
      within(month).getByRole("button", { name: "Einträge zeigen: November 2026" }),
    );
    expect(await screen.findByText("Korrektur, 1 Eintrag")).toBeOnTheScreen();
    expect(screen.getByText("-20,00 €")).toBeOnTheScreen();
  });
});

describe("what the cost page says beside the costs", () => {
  it("names the provider and leads to its own statement", async () => {
    const opened = jest.spyOn(Linking, "openURL").mockResolvedValue();
    await renderCosts(serve({ ...EMPTY_LEDGER, hosting: STATED.hosting }));
    const panel = within(await screen.findByTestId("cost-hosting"));
    const provider = inSentence("Example Hosting");
    expect(
      panel.getByRole("heading", { name: `Whitespace runs at ${provider}` }),
    ).toBeOnTheScreen();
    expect(panel.getByText(/Whitespace does not check that statement/)).toBeOnTheScreen();
    await fireEvent.press(panel.getByRole("link"));
    expect(opened.mock.calls).toEqual([["https://hosting.example/energy"]]);
    opened.mockRestore();
  });

  it("says how much electricity the servers take, and on a press what that leaves out", async () => {
    await renderCosts(serve({ ...EMPTY_LEDGER, electricity: STATED.electricity }));
    const panel = within(await screen.findByTestId("cost-electricity"));
    expect(panel.getByText(/together take about 5 to 40 watts, day and night/)).toBeOnTheScreen();
    expect(panel.getByText(/as much as 1 to 8 LED lamps of 5 watts/)).toBeOnTheScreen();
    expect(panel.getByText(/^In 30 days it comes to about 3\.6 to 29.kWh\.$/)).toBeOnTheScreen();
    expect(panel.queryByText(en["costs.electricityLeftOut"])).toBeNull();
    await fireEvent.press(panel.getByRole("button", { name: en["electricity.how"] }));
    for (const id of ["How", "LeftOut", "Co2"] as const) {
      expect(panel.getByText(en[`costs.electricity${id}`])).toBeOnTheScreen();
    }
  });

  it("shows the share of accounts with a computer of their own once people can connect one", async () => {
    const months = page([{ ...november(), node_share_basis_points: 125 }]);
    await renderCosts(serve(months));
    await screen.findByTestId("cost-month-2026-11");
    expect(screen.queryByText(/a computer they chose/)).toBeNull();
    // Nor is there a panel about a provider that nobody named.
    expect(screen.queryByTestId("cost-hosting")).toBeNull();
    await screen.unmount();
    mockOpen = true;
    await renderCosts(serve(months));
    expect(
      await screen.findByText(/^1\.25% of the accounts .* a computer they chose/),
    ).toBeOnTheScreen();
  });
});

/** The rate of 3.81 percent that follows from October to December 2026. */
const CALCULATION = {
  quarter: "2026-10",
  calculated_on: "2027-01-15",
  since: "2027-02-01",
  costs_minor: "1500000",
  borne_minor: "6900",
  late_costs_minor: "0",
  commission_minor: "4000000",
  support_minor: "90000",
  reserve_before_minor: "0",
  founders_minor: "0",
  reserve_minor: "2583100",
  reserve_target_minor: "3013800",
  reserve_top_up_minor: "107675",
  needed_minor: "1524575",
  volume_minor: "40000000",
};

/** The page of a hub that takes payments, at `rate` by `calculation`, with `nextRate` after it. */
const paying = (
  rate: number,
  calculation: typeof CALCULATION | null,
  payments: WireMonth["payments"] = null,
  nextRate: number | null = null,
): WireMonths => ({
  ...page([{ ...november(), payments }]),
  commission: {
    rate_basis_points: rate,
    ceiling_basis_points: 1000,
    reserve_months: 6,
    next: calculation && { quarter: "2027-01", from: "2027-05-01", rate_basis_points: nextRate },
    calculation,
  },
});

describe("the payments on the cost page", () => {
  it("shows what came in and went out, and that an amount waits, not that it is zero", async () => {
    const amounts = { commission_minor: "120000", support_minor: null, borne_minor: "2300" };
    await renderCosts(serve(paying(1000, null, { ...amounts, difference_minor: "-420540" })));
    const month = await screen.findByTestId("cost-month-2026-11");
    expect(texts(within(month).getByLabelText("Payments in November 2026"))).toEqual([
      en["costs.commission"],
      "€1,200.00",
      en["costs.support"],
      en["costs.waiting"],
      en["costs.borne"],
      "-€23.00",
    ]);
    const shown = texts(month);
    const at = shown.indexOf("After these payments and the costs above, €4,205.40 is missing.");
    expect(shown[at + 1]).toBe(en["costs.withoutWaiting"]);
    expect(screen.getByText(en["costs.waits"])).toBeOnTheScreen();
    // No rate was calculated yet: the panel says so, and shows no number.
    const panel = texts(screen.getByTestId("cost-commission"));
    expect(panel.slice(2)).toEqual([en["costs.rateStart"], en["costs.rateFirst"]]);
    expect(screen.queryByText(en["costs.notYet"])).toBeNull();
  });

  it.each([
    ["420540", "After these payments and the costs above, €4,205.40 is left."],
    ["0", en["costs.even"]],
  ])("says what a month with a difference of %s leaves", async (difference_minor, words) => {
    const amounts = { commission_minor: "960000", support_minor: "0", borne_minor: "0" };
    await renderCosts(serve(paying(1000, null, { ...amounts, difference_minor })));
    const month = await screen.findByTestId("cost-month-2026-11");
    expect(texts(month)).toContain(words);
  });

  it("says how the rate follows from the numbers, and when it can change, in German too", async () => {
    await renderCosts(serve(paying(381, CALCULATION)), "de");
    const panel = await screen.findByTestId("cost-commission");
    const shown = texts(panel);
    expect(shown[0]).toBe("Provision: 3,81 %, einschließlich etwaiger Umsatzsteuer");
    expect(shown[2]).toMatch(/seit dem 1\. Februar 2027\. .* Oktober 2026 bis Dezember 2026,/);
    expect(shown.slice(3, 16)).toEqual([
      de["costs.rateCosts"],
      "15.000,00 €",
      de["costs.borne"],
      "69,00 €",
      de["costs.reserveMissing"],
      "1.076,75 €",
      de["costs.support"],
      "-900,00 €",
      de["costs.rateNeeded"],
      "15.245,75 €",
      de["costs.rateVolume"],
      "400.000,00 €",
      "Was sie einbringen muss, geteilt durch diese Zahlungen und abgerundet, ergibt 3,81 %.",
    ]);
    expect(shown.at(-1)).toMatch(/frühestens ab dem 1\. Mai 2027\. .* Januar 2027 bis März 2027 /);
  });

  it.each([
    ["at the upper limit", 1000, {}, /keep 10% of these payments or more/],
    ["with no payments counted", 1000, { volume_minor: "0" }, /No payments are counted/],
    ["with nothing to bring in", 0, { needed_minor: "-1" }, /so there is no commission/],
    ["with a reserve above its target", 381, { reserve_top_up_minor: "-1" }, /More in the reserve/],
    ["after which a set one comes", 381, {}, /from May 1, 2027 and is 6\.85%\./],
    ["with a late cost", 381, { late_costs_minor: "4000" }, /entered late/],
  ])("explains a rate %s", async (_, rate, numbers, words) => {
    await renderCosts(serve(paying(rate, { ...CALCULATION, ...numbers }, null, 685)));
    expect(texts(await screen.findByTestId("cost-commission")).join("\n")).toMatch(words);
  });
});

describe("the cost page in pages", () => {
  it("reads the next page with the month the hub named", async () => {
    const { seen } = await renderCosts((before) =>
      before === "2026-11" ? page([plainMonth("2026-10", "100")]) : page([november()], "2026-11"),
    );
    await screen.findByTestId("cost-month-2026-11");
    await fireEvent.press(screen.getByRole("button", { name: en["costs.loadMore"] }));
    expect(await screen.findByTestId("cost-month-2026-10")).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["costs.loadMore"] })).toBeNull();
    expect(seen).toEqual([null, "2026-11"]);
  });
});

describe("reading the costs again", () => {
  it("reads the newest months on the refresh button, with the months on screen while it reads", async () => {
    let release: (reply: Reply) => void = () => {};
    let reads = 0;
    const { seen } = await renderCosts(() =>
      ++reads === 1
        ? page([plainMonth("2026-10", "100")])
        : new Promise<Reply>((done) => {
            release = done;
          }),
    );
    await screen.findByTestId("cost-month-2026-10");
    await fireEvent.press(screen.getByRole("button", { name: en["costs.refresh"] }));
    expect(seen).toEqual([null, null]);
    expect(screen.getByTestId("cost-month-2026-10")).toBeOnTheScreen();
    await act(async () => release(page([november(), plainMonth("2026-10", "100")])));
    expect(await screen.findByTestId("cost-month-2026-11")).toBeOnTheScreen();
    expect(screen.getByTestId("cost-month-2026-10")).toBeOnTheScreen();
  });
});

describe("a ledger without months", () => {
  it("says that no costs were entered yet, not that something failed", async () => {
    await renderCosts(serve(EMPTY_LEDGER));
    expect(await screen.findByText(en["costs.emptyTitle"])).toBeOnTheScreen();
    expect(screen.getByText(en["costs.emptyBody"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  });

  it("says that the current month shows once it is over", async () => {
    await renderCosts(serve(page([])));
    expect(await screen.findByText(en["costs.openTitle"])).toBeOnTheScreen();
    expect(screen.getByText(en["costs.openBody"])).toBeOnTheScreen();
  });
});

describe("a read that fails", () => {
  it("offline, says so and reads again on Try again", async () => {
    let online = false;
    const { seen } = await renderCosts(() =>
      online ? page([november()]) : { kind: "unreachable" },
    );
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    online = true;
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByTestId("cost-month-2026-11")).toBeOnTheScreen();
    expect(seen).toHaveLength(2);
  });

  it("at the rate limit, says how long to wait", async () => {
    // The hub's Retry-After of 120 seconds, read when the answer arrived,
    // on the fake clock that renderRouter turned on.
    const now = Date.UTC(2026, 11, 1);
    await renderCosts(() => {
      jest.setSystemTime(now);
      return { kind: "rate_limited", retryAt: now / 1000 + 120 };
    });
    expect(await screen.findByText(/Try again in 2 minutes\.$/)).toBeOnTheScreen();
    expect(screen.getByRole("button", { name: en["common.tryAgain"] })).toBeOnTheScreen();
  });

  it("on iOS and Android, says to update the app for an answer this version cannot read, without another try", async () => {
    const unknown = JSON.parse(JSON.stringify(page([november()])));
    unknown.months[0].categories[0].category = "marketing";
    await renderCosts(() => unknown);
    expect(await screen.findByText(en["costs.unreadableApp"])).toBeOnTheScreen();
    expect(screen.queryByText(en["problem.server"])).toBeNull();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  });

  it("on the web, says to reload the page for an answer this version cannot read", async () => {
    const platform = jest.replaceProperty(Platform, "OS", "web");
    try {
      const unknown = JSON.parse(JSON.stringify(page([november()])));
      unknown.months[0].categories[0].category = "marketing";
      await renderCosts(() => unknown);
      expect(await screen.findByText(en["costs.unreadableWeb"])).toBeOnTheScreen();
      expect(screen.queryByText(en["costs.unreadableApp"])).toBeNull();
      expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
    } finally {
      platform.restore();
    }
  });

  it("with a next page this version cannot read, keeps the months and offers no other try", async () => {
    const unknown = JSON.parse(JSON.stringify(page([plainMonth("2026-10", "100")])));
    unknown.months[0].entered[0].kind = "refund";
    await renderCosts((before) => (before === null ? page([november()], "2026-11") : unknown));
    await screen.findByTestId("cost-month-2026-11");
    await fireEvent.press(screen.getByRole("button", { name: en["costs.loadMore"] }));
    expect(await screen.findByText(en["costs.unreadableApp"])).toBeOnTheScreen();
    expect(screen.getByTestId("cost-month-2026-11")).toBeOnTheScreen();
    expect(screen.queryByTestId("cost-month-2026-10")).toBeNull();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  });

  it("with a next page that repeats a month on screen, keeps the months once", async () => {
    await renderCosts(() => page([november()], "2026-11"));
    await screen.findByTestId("cost-month-2026-11");
    await fireEvent.press(screen.getByRole("button", { name: en["costs.loadMore"] }));
    expect(await screen.findByText(en["costs.unreadableApp"])).toBeOnTheScreen();
    expect(screen.getAllByTestId("cost-month-2026-11")).toHaveLength(1);
  });

  it("refused by the hub, offers no other try", async () => {
    await renderCosts(() => ({ kind: "refused" }));
    expect(await screen.findByText(en["problem.refused"])).toBeOnTheScreen();
    expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  });

  it("on the next page, keeps the months and tries that page again", async () => {
    let fail = true;
    await renderCosts((before) =>
      before === null
        ? page([november()], "2026-11")
        : fail
          ? { kind: "unreachable" }
          : page([plainMonth("2026-10", "100")]),
    );
    await screen.findByTestId("cost-month-2026-11");
    await fireEvent.press(screen.getByRole("button", { name: en["costs.loadMore"] }));
    expect(await screen.findByText(en["problem.unreachable"])).toBeOnTheScreen();
    expect(screen.getByTestId("cost-month-2026-11")).toBeOnTheScreen();
    fail = false;
    await fireEvent.press(screen.getByRole("button", { name: en["common.tryAgain"] }));
    expect(await screen.findByTestId("cost-month-2026-10")).toBeOnTheScreen();
  });
});
