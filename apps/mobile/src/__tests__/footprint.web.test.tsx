// Runs the footprint with react-native-web in a DOM, where focus is the
// browser's: "Show more" leaves the screen while its page is read, and focus
// must land on a day row instead of falling to the page's start.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { type FootprintReader, FootprintScreen } from "../footprint/FootprintScreen";
import type { UsageDay } from "../footprint/store";
import type { Page } from "../state/pagedList";
import { PHONE } from "../testing/screens";

type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const en = MESSAGES.en;

let root: Root | null = null;
let container: HTMLElement | null = null;

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  root = null;
  container = null;
});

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

async function press(name: string) {
  for (let round = 0; round < 20; round += 1) {
    const found = [...document.querySelectorAll<HTMLElement>('[role="button"]')].find(
      (element) => element.textContent === name,
    );
    if (found !== undefined) {
      await act(async () => {
        found.focus();
        found.click();
      });
      for (let settle = 0; settle < 10; settle += 1) await act(async () => {});
      return;
    }
    await act(async () => {});
  }
  throw new Error(`No button ${name}`);
}

const DEC15 = { day: "2026-12-15", stored: String(86_400n * 1_000_000_000n), served: "52428800" };
const DEC10 = { day: "2026-12-10", stored: String(86_400n * 500_000_000n), served: "10000000" };

it("moves focus to the first new day after Show more", async () => {
  let page = 0;
  const reader: FootprintReader = async () => {
    page += 1;
    if (page === 1) return { ok: true, value: usagePage([DEC15], "2026-12-15") };
    return { ok: true, value: usagePage([DEC10]) };
  };
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const routes = {
    index: () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={en}>
          <ThemeProvider>
            <FootprintScreen read={reader} />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
  for (let settle = 0; settle < 10; settle += 1) await act(async () => {});
  const dayRows = () =>
    [...document.querySelectorAll<HTMLElement>('[data-testid^="footprint-day-"]')].map(
      (el) => el.dataset["testid"],
    );
  expect(dayRows()).toEqual(["footprint-day-2026-12-15"]);
  await press(en["footprint.more"]);
  expect(dayRows()).toEqual(["footprint-day-2026-12-15", "footprint-day-2026-12-10"]);
  const focused = document.activeElement?.closest("[data-testid]");
  expect(focused?.getAttribute("data-testid")).toBe("footprint-day-2026-12-10");
});
