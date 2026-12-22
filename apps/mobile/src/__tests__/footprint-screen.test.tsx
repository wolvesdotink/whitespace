import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { Stack } from "expo-router";
import { act, fireEvent, renderRouter, screen, within } from "expo-router/testing-library";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { type FootprintReader, FootprintScreen } from "../footprint/FootprintScreen";
import type { UsageDay } from "../footprint/store";
import type { Problem } from "../session/problems";
import type { Page } from "../state/pagedList";
import { PHONE } from "../testing/screens";

const en = MESSAGES.en;
const de = MESSAGES.de;

type Reply = Page<UsageDay> | Problem;

async function renderFootprint(
  reply: (cursor: string | null) => Reply | Promise<Reply>,
  locale: "en" | "de" = "en",
) {
  const seen: (string | null)[] = [];
  const reader: FootprintReader = async (cursor) => {
    seen.push(cursor);
    const answer = await reply(cursor);
    if ("kind" in answer && typeof answer.kind === "string" && !("items" in answer)) {
      return { ok: false, problem: answer as Problem };
    }
    return { ok: true, value: answer as Page<UsageDay> };
  };
  await act(async () => {
    renderRouter(
      {
        _layout: () => <Stack screenOptions={{ headerShown: false }} />,
        index: () => (
          <SafeAreaProvider initialMetrics={PHONE}>
            <IntlProvider locale={locale} messages={MESSAGES[locale]}>
              <ThemeProvider scheme="light">
                <FootprintScreen read={reader} />
              </ThemeProvider>
            </IntlProvider>
          </SafeAreaProvider>
        ),
      },
      { initialUrl: "/" },
    );
  });
  return { seen };
}

function usagePage(
  days: { day: string; stored: string; served: string }[],
  next: string | null = null,
): Page<UsageDay> {
  return {
    items: days.map((d) => ({
      id: d.day,
      day: d.day,
      storedByteSeconds: BigInt(d.stored),
      servedBytes: BigInt(d.served),
    })),
    nextCursor: next,
  };
}

const DECEMBER_15 = {
  day: "2026-12-15",
  stored: String(86_400n * 1_000_000_000n),
  served: "52428800",
};

const DECEMBER_10 = {
  day: "2026-12-10",
  stored: String(86_400n * 500_000_000n),
  served: "10000000",
};

describe("the footprint screen", () => {
  it("shows the days with the sum's exact range and numbers", async () => {
    await renderFootprint(() => usagePage([DECEMBER_15, DECEMBER_10]));
    const day15 = await screen.findByTestId("footprint-day-2026-12-15");
    // The item is the list's own child and names the whole day.
    expect(day15.props["role"]).toBe("listitem");
    expect(day15.props["accessibilityLabel"]).toMatch(/December 15, 2026: 1\.0.GB/);
    expect(within(day15).getByText(/1\.0.GB/)).toBeTruthy();
    expect(within(day15).getByText(/52\.4.MB/)).toBeTruthy();
    const day10 = screen.getByTestId("footprint-day-2026-12-10");
    expect(within(day10).getByText(/500\.0.MB/)).toBeTruthy();
    const summary = screen.getByTestId("footprint-summary");
    expect(within(summary).getByText(/December 10, 2026 to December 15, 2026/)).toBeTruthy();
    // 1.5 GB-days over the six calendar days from the 10th to the 15th.
    expect(within(summary).getByText(/Average storage: 250\.0.MB/)).toBeTruthy();
    expect(within(summary).getByText(/Total served: 62\.4.MB/)).toBeTruthy();
  });

  it("shows a single-date heading when only one day is loaded", async () => {
    await renderFootprint(() => usagePage([DECEMBER_15]));
    await screen.findByTestId("footprint-day-2026-12-15");
    const summary = screen.getByTestId("footprint-summary");
    expect(within(summary).getByText(/December 15, 2026/)).toBeTruthy();
    expect(within(summary).queryByText(/ to /)).toBeNull();
  });

  it("shows the empty state with the explaining paragraph", async () => {
    await renderFootprint(() => usagePage([]));
    expect(await screen.findByText(en["footprint.empty"])).toBeTruthy();
    expect(screen.queryByTestId("footprint-summary")).toBeNull();
    expect(screen.getByText(en["footprint.explain"])).toBeTruthy();
  });

  it("shows a failure with Try again", async () => {
    let calls = 0;
    await renderFootprint(() => {
      calls += 1;
      if (calls === 1) return { kind: "unexpected" } as Problem;
      return usagePage([DECEMBER_15]);
    });
    const tryAgain = await screen.findByText(en["common.tryAgain"]);
    expect(tryAgain).toBeTruthy();
    await act(async () => {
      fireEvent.press(tryAgain);
    });
    await screen.findByTestId("footprint-day-2026-12-15");
  });

  it("loads more days, updates the sum's range and numbers", async () => {
    await renderFootprint((cursor) => {
      if (cursor === null) {
        return usagePage([DECEMBER_15], "2026-12-15");
      }
      return usagePage([DECEMBER_10]);
    });
    await screen.findByTestId("footprint-day-2026-12-15");
    const summary = screen.getByTestId("footprint-summary");
    expect(within(summary).getByText(/December 15, 2026/)).toBeTruthy();
    expect(within(summary).queryByText(/December 10/)).toBeNull();
    expect(within(summary).getByText(/Average storage: 1\.0.GB/)).toBeTruthy();
    expect(within(summary).getByText(/Total served: 52\.4.MB/)).toBeTruthy();
    const more = screen.getByText(en["footprint.more"]);
    await act(async () => {
      fireEvent.press(more);
    });
    await screen.findByTestId("footprint-day-2026-12-10");
    const after = within(screen.getByTestId("footprint-summary"));
    expect(after.getByText(/December 10, 2026 to December 15, 2026/)).toBeTruthy();
    expect(after.getByText(/Average storage: 250\.0.MB/)).toBeTruthy();
    expect(after.getByText(/Total served: 62\.4.MB/)).toBeTruthy();
  });

  it("wraps day rows in a list", async () => {
    await renderFootprint(() => usagePage([DECEMBER_15]));
    await screen.findByTestId("footprint-day-2026-12-15");
    const list = screen.getByTestId("footprint-days");
    expect(list).toBeTruthy();
    expect(list.props["role"]).toBe("list");
  });

  it("shows in German", async () => {
    await renderFootprint(() => usagePage([DECEMBER_15, DECEMBER_10]), "de");
    await screen.findByTestId("footprint-day-2026-12-15");
    expect(screen.getByText(de["footprint.title"])).toBeTruthy();
  });
});
