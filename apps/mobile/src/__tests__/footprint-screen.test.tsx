import { MESSAGES } from "@whitespace/i18n";
import { fireEvent, screen, within } from "expo-router/testing-library";
import { readCostPage } from "../costs/months";
import { CostStore } from "../costs/store";
import { FootprintScreen } from "../footprint/FootprintScreen";
import { parseUsagePage, usageReader } from "../footprint/store";
import type { Problem } from "../session/problems";
import { page, STATED } from "../testing/costs";
import { memoryApi, OWN_NODE } from "../testing/memoryApi";
import { renderScreens } from "../testing/screens";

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

const wire = (day: string, gigabytes: number, served: string) => ({
  day,
  stored_byte_seconds: String(86_400n * BigInt(gigabytes * 1_000_000_000)),
  served_bytes: served,
  transcode_milliseconds: "0",
});
const DECEMBER_15 = wire("2026-12-15", 1, "52428800");
const DECEMBER_10 = wire("2026-12-10", 0.5, "10000000");

/** The public costs of a hub whose operator states `prices` and `electricity`, or that gives the problem. */
const costs = (
  prices: typeof PRICES | Problem | null,
  electricity: typeof STATED.electricity | null = null,
) =>
  new CostStore(async (before) =>
    prices !== null && "kind" in prices
      ? { ok: false, problem: prices }
      : readCostPage({ ...page([]), prices, electricity }, before),
  );
const PRICES = { stored_gb_month: "4", served_gb: "1.009" };

/** Shows the screen over a hub that gives `answers` in turn: the days of a page, or a problem. */
async function renderFootprint(
  answers: (ReturnType<typeof wire>[] | Problem)[],
  locale: "en" | "de" = "en",
  prices: Parameters<typeof costs>[0] = PRICES,
  electricity: Parameters<typeof costs>[1] = null,
) {
  const read = async (before: string | null) => {
    const answer = answers.shift() ?? [];
    if (!Array.isArray(answer)) return { ok: false, problem: answer } as const;
    // Another page follows while there is another answer.
    const next = answers.length > 0 ? (answer.at(-1)?.day ?? null) : null;
    return parseUsagePage({ days: answer, next_before: next }, before);
  };
  const memory = memoryApi();
  memory.queue("readNode", { ok: true, value: OWN_NODE });
  const index = () => (
    <FootprintScreen
      read={read}
      readNode={memory.api.readNode}
      costs={costs(prices, electricity)}
    />
  );
  await renderScreens(memory.api, { index }, "/", { locale });
  return memory;
}

it("says of a connected computer that no number counts it, and asks for none while the way there is hidden", async () => {
  const hidden = await renderFootprint([[DECEMBER_15]]);
  await screen.findByTestId("footprint-summary");
  expect(hidden.requests).toEqual([]);
  await screen.unmount();
  mockOpen = true;
  await renderFootprint([[DECEMBER_15]]);
  const panel = within(await screen.findByTestId("footprint-computer"));
  expect(panel.getByText(OWN_NODE.base_url)).toBeOnTheScreen();
  expect(panel.getByText(/^It did not answer the last check/)).toBeOnTheScreen();
  expect(panel.getByText(en["computer.footprint"])).toBeOnTheScreen();
});

it("shows a day, then with Show more the earlier ones, and the sum of the days shown", async () => {
  await renderFootprint([[DECEMBER_15], [DECEMBER_10]]);
  const day15 = await screen.findByTestId("footprint-day-2026-12-15");
  // The item is the list's own child and names the whole day.
  expect(screen.getByTestId("footprint-days").props["role"]).toBe("list");
  expect(day15.props["role"]).toBe("listitem");
  expect(day15.props["accessibilityLabel"]).toMatch(/December 15, 2026: 1\.0.GB.*52\.4.MB/);
  expect(within(day15).getByText(/1\.0.GB/)).toBeOnTheScreen();
  expect(within(day15).getByText(/52\.4.MB/)).toBeOnTheScreen();
  const summary = () => within(screen.getByTestId("footprint-summary"));
  expect(summary().getByText("December 15, 2026")).toBeOnTheScreen();
  expect(summary().getByText(/Average storage: 1\.0.GB/)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["footprint.more"] }));
  const day10 = await screen.findByTestId("footprint-day-2026-12-10");
  expect(within(day10).getByText(/500\.0.MB/)).toBeOnTheScreen();
  expect(summary().getByText("December 10, 2026 to December 15, 2026")).toBeOnTheScreen();
  // 1.5 GB-days over the six calendar days from the 10th to the 15th.
  expect(summary().getByText(/Average storage: 250\.0.MB/)).toBeOnTheScreen();
  expect(summary().getByText(/Total served: 62\.4.MB/)).toBeOnTheScreen();
});

it("estimates what the days shown would cost in a month, and says what the estimate is made of", async () => {
  await renderFootprint([[DECEMBER_15], [DECEMBER_10]]);
  const summary = () => within(screen.getByTestId("footprint-summary"));
  // 1 GB at 4, and 30 times 0.0524288 GB at 1.009.
  expect(await screen.findByText("Estimated cost: about €5.59 a month")).toBeOnTheScreen();
  expect(
    summary().getByText(
      /^This is an estimate, .* at €4\.00 per GB a month, .* at €1\.009 per GB, .* salaries, is not in it\.$/,
    ),
  ).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["footprint.more"] }));
  // Over six days: 0.25 GB at 4, and 5 times 0.0624288 GB at 1.009.
  expect(await summary().findByText("Estimated cost: about €1.31 a month")).toBeOnTheScreen();
  expect(screen.queryByText(en["footprint.saving"])).toBeNull();
});

it("says in German that an estimate is below a cent, and what a chosen computer would save once people can connect one", async () => {
  mockOpen = true;
  await renderFootprint([[DECEMBER_10]], "de", { stored_gb_month: "0.01", served_gb: "0" });
  expect(
    await screen.findByText(/^Geschätzte Kosten: weniger als 0,01.€ im Monat$/),
  ).toBeOnTheScreen();
  expect(screen.getByText(de["footprint.saving"])).toBeOnTheScreen();
});

it.each([
  ["no price is stated", null, en["footprint.noPrices"]],
  ["the prices do not arrive", { kind: "unreachable" }, en["problem.unreachable"]],
] as const)("gives no estimate when %s, and says so", async (_, prices, words) => {
  await renderFootprint([[DECEMBER_15]], "en", prices);
  expect(await screen.findByText(words)).toBeOnTheScreen();
  expect(screen.queryByText(/Estimated cost/)).toBeNull();
});

it("gives the electricity of the storage as a range and none for what was sent, and says why on a press", async () => {
  await renderFootprint([[DECEMBER_15]], "en", null, STATED.electricity);
  expect(
    await screen.findByText(/^Electricity for this storage: about 1 to 10.Wh a month$/),
  ).toBeOnTheScreen();
  expect(
    screen.getByText("An LED lamp of 5 watts takes as much in 12 minutes to 2 hours."),
  ).toBeOnTheScreen();
  expect(screen.getByText(en["footprint.electricitySent"])).toBeOnTheScreen();
  expect(screen.queryByText(en["footprint.electricityWhySent"])).toBeNull();
  await fireEvent.press(screen.getByRole("button", { name: en["electricity.how"] }));
  expect(screen.getByText(/puts that at 1 to 10.Wh a month for each GB/)).toBeOnTheScreen();
  expect(screen.getByText(en["footprint.electricityWhySent"])).toBeOnTheScreen();
  expect(screen.getByText(en["footprint.electricityLeftOut"])).toBeOnTheScreen();
});

it("says nothing of the electricity of storage where nothing is stored", async () => {
  await renderFootprint([[wire("2026-12-15", 0, "5000000")]], "en", null, STATED.electricity);
  expect(await screen.findByText(en["footprint.electricitySent"])).toBeOnTheScreen();
  expect(screen.queryByText(/^Electricity for this storage/)).toBeNull();
  expect(screen.queryByText(/LED lamp/)).toBeNull();
});

it("says in German that a little storage takes less than a watt-hour, and nothing where no electricity is stated", async () => {
  const little = [[wire("2026-12-15", 0.05, "0")]];
  await renderFootprint([...little], "de", PRICES, STATED.electricity);
  expect(await screen.findByText(de["footprint.electricityLittle"])).toBeOnTheScreen();
  expect(screen.getByText(de["footprint.electricityLampLittle"])).toBeOnTheScreen();
  await screen.unmount();
  await renderFootprint([...little], "de");
  expect(await screen.findByText(/^Geschätzte Kosten/)).toBeOnTheScreen();
  expect(screen.queryByText(/Strom/)).toBeNull();
});

it("says in German what the days hold", async () => {
  await renderFootprint([[DECEMBER_15, DECEMBER_10]], "de");
  const day = await screen.findByTestId("footprint-day-2026-12-10");
  expect(day.props["accessibilityLabel"]).toMatch(/^10\. Dezember 2026: 500,0.MB/);
  expect(screen.getByText("10. Dezember 2026 bis 15. Dezember 2026")).toBeOnTheScreen();
  expect(screen.getByText(de["footprint.title"])).toBeOnTheScreen();
});

it("asks for the usage and the computer of an organisation and speaks of neither as the reader's own", async () => {
  mockOpen = true;
  const memory = memoryApi();
  const page = { days: [DECEMBER_15], next_before: null };
  memory.queue("readUsage", { ok: true, value: page });
  memory.queue("readNode", { ok: true, value: OWN_NODE });
  const north = "b".repeat(32);
  await renderScreens(memory.api, {
    index: () => (
      <FootprintScreen
        voice
        readNode={() => memory.api.readNode(north)}
        read={usageReader(memory.api, north)}
        costs={costs(PRICES)}
      />
    ),
  });
  expect(await screen.findByTestId("footprint-day-2026-12-15")).toBeOnTheScreen();
  expect(screen.getByText(en["footprint.voice.intro"])).toBeOnTheScreen();
  expect(await screen.findByText(/^Estimated cost: /)).toBeOnTheScreen();
  expect(screen.getByText(en["footprint.saving"])).toBeOnTheScreen();
  expect(screen.queryByText(/\byour\b/i)).toBeNull();
  expect(await screen.findByText(en["computer.voice.yours"])).toBeOnTheScreen();
  expect(memory.requests.toSorted()).toEqual([
    `GET /costs/usage?organisation=${north}`,
    `GET /media/nodes?organisation=${north}`,
  ]);
});

it("shows the empty state with the explaining paragraph", async () => {
  await renderFootprint([[]]);
  expect(await screen.findByText(en["footprint.empty"])).toBeOnTheScreen();
  expect(screen.queryByTestId("footprint-summary")).toBeNull();
  expect(screen.getByText(en["footprint.explain"])).toBeOnTheScreen();
});

it("offers Try again after a failure, but not for an answer this version cannot read", async () => {
  await renderFootprint([{ kind: "unexpected" }, [DECEMBER_15], { kind: "footprint_unreadable" }]);
  await fireEvent.press(await screen.findByRole("button", { name: en["common.tryAgain"] }));
  await fireEvent.press(await screen.findByRole("button", { name: en["footprint.more"] }));
  expect(await screen.findByText(en["footprint.unreadableApp"])).toBeOnTheScreen();
  expect(screen.queryByRole("button", { name: en["common.tryAgain"] })).toBeNull();
  expect(screen.getByTestId("footprint-day-2026-12-15")).toBeOnTheScreen();
});
