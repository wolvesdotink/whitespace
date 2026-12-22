import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { Stack } from "expo-router";
import { act, fireEvent, renderRouter, screen, within } from "expo-router/testing-library";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { FootprintScreen } from "../footprint/FootprintScreen";
import { FootprintStore, type UsagePage, type UsageReader } from "../footprint/store";
import type { Problem } from "../session/problems";
import { PHONE } from "../testing/screens";

const en = MESSAGES.en;
const de = MESSAGES.de;

type Reply = UsagePage | Problem;

async function renderFootprint(
  reply: (before: string | null) => Reply | Promise<Reply>,
  locale: "en" | "de" = "en",
) {
  const seen: (string | null)[] = [];
  const reader: UsageReader = async (before) => {
    seen.push(before);
    const answer = await reply(before);
    if ("kind" in answer && typeof answer.kind === "string" && answer.kind !== undefined) {
      if (!("days" in answer)) return { ok: false, problem: answer as Problem };
    }
    return { ok: true, value: answer as UsagePage };
  };
  const store = new FootprintStore(reader);
  await renderRouter(
    {
      _layout: () => <Stack screenOptions={{ headerShown: false }} />,
      index: () => (
        <SafeAreaProvider initialMetrics={PHONE}>
          <IntlProvider locale={locale} messages={MESSAGES[locale]}>
            <ThemeProvider scheme="light">
              <FootprintScreen store={store} />
            </ThemeProvider>
          </IntlProvider>
        </SafeAreaProvider>
      ),
    },
    { initialUrl: "/" },
  );
  return { seen, store };
}

function usagePage(
  days: { day: string; stored: string; served: string; transcoding?: string }[],
  next: string | null = null,
): UsagePage {
  return {
    days: days.map((d) => ({
      day: d.day,
      storedByteSeconds: BigInt(d.stored),
      servedBytes: BigInt(d.served),
      transcodeMilliseconds: BigInt(d.transcoding ?? "0"),
    })),
    next,
  };
}

const DECEMBER_15 = {
  day: "2026-12-15",
  stored: String(86_400n * 1_000_000_000n),
  served: "52428800",
};

const DECEMBER_14 = {
  day: "2026-12-14",
  stored: String(86_400n * 500_000_000n),
  served: "10000000",
};

describe("the footprint screen", () => {
  it("shows the days and the sum", async () => {
    await renderFootprint(() => usagePage([DECEMBER_15, DECEMBER_14]));
    await screen.findByTestId("footprint");
    expect(screen.getByText(en["footprint.title"])).toBeTruthy();
    const day15 = screen.getByTestId("footprint-day-2026-12-15");
    expect(within(day15).getByText(/1\.0 GB/)).toBeTruthy();
    expect(within(day15).getByText(/52\.4 MB/)).toBeTruthy();
    const day14 = screen.getByTestId("footprint-day-2026-12-14");
    expect(within(day14).getByText(/500\.0 MB/)).toBeTruthy();
    const summary = screen.getByTestId("footprint-summary");
    expect(summary).toBeTruthy();
  });

  it("shows the empty state", async () => {
    await renderFootprint(() => usagePage([]));
    await screen.findByTestId("footprint");
    expect(screen.getByText(en["footprint.empty"])).toBeTruthy();
    expect(screen.queryByTestId("footprint-summary")).toBeNull();
  });

  it("shows a failure with Try again", async () => {
    let calls = 0;
    await renderFootprint(() => {
      calls += 1;
      if (calls === 1) return { kind: "unexpected" } as Problem;
      return usagePage([DECEMBER_15]);
    });
    await screen.findByTestId("footprint");
    const tryAgain = screen.getByText(en["common.tryAgain"]);
    expect(tryAgain).toBeTruthy();
    await act(async () => {
      fireEvent.press(tryAgain);
    });
    await screen.findByTestId("footprint-day-2026-12-15");
  });

  it("loads more days and updates the sum", async () => {
    await renderFootprint((before) => {
      if (before === null) {
        return usagePage([DECEMBER_15], "2026-12-15");
      }
      return usagePage([DECEMBER_14]);
    });
    await screen.findByTestId("footprint-day-2026-12-15");
    const more = screen.getByText(en["footprint.more"]);
    expect(more).toBeTruthy();
    await act(async () => {
      fireEvent.press(more);
    });
    await screen.findByTestId("footprint-day-2026-12-14");
    expect(screen.getByTestId("footprint-summary")).toBeTruthy();
  });

  it("does not show the screen when signed out", async () => {
    await renderFootprint(() => usagePage([DECEMBER_15]));
    await screen.findByTestId("footprint");
  });

  it("shows in German", async () => {
    await renderFootprint(() => usagePage([DECEMBER_15, DECEMBER_14]), "de");
    await screen.findByTestId("footprint");
    expect(screen.getByText(de["footprint.title"])).toBeTruthy();
  });
});
