// Runs the search and the footprint with react-native-web in a DOM, where focus is the
// browser's: it must not fall to the page when a control leaves the screen.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactElement, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { CostStore } from "../costs/store";
import { ExploreScreen } from "../explore/ExploreScreen";
import { FootprintScreen } from "../footprint/FootprintScreen";
import { deferred, memoryApi, profileOf } from "../testing/memoryApi";
import { PHONE } from "../testing/screens";

// The package has no @types/react-dom, so this names the two calls it uses.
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

const button = (name: string) =>
  [...document.querySelectorAll<HTMLElement>('[role="button"]')].find(
    (element) => (element.getAttribute("aria-label") ?? element.textContent) === name,
  );
const settle = async () => {
  for (let round = 0; round < 20; round += 1) await act(async () => {});
};

/** Presses the button whose text is `name`, and lets the answer settle. */
async function press(name: string) {
  const found = button(name);
  if (found === undefined) throw new Error(`No button ${name}`);
  // A person's press focuses the button, so focus falls to the page when the button leaves.
  await act(async () => {
    found.focus();
    found.click();
  });
  await settle();
}

async function type(text: string) {
  const field = document.querySelector<HTMLInputElement>("input");
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(field, text);
    field?.dispatchEvent(new Event("input", { bubbles: true }));
  });
}

async function open(page: ReactElement) {
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const routes = {
    index: () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={en}>
          <ThemeProvider>{page}</ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
  await settle();
}

/** The Explore tab over a hub with three accounts that "ada" finds, two on a page. */
async function openExplore() {
  const accounts = ["b", "c", "d"].map((letter) => letter.repeat(32));
  const profiles = new Map(
    accounts.map((account, at) => [account, profileOf(account, `ada.${at}`, `Ada ${at}`)]),
  );
  const page = { description: "", members: [], invitations: [], website: "https://a.example" };
  const organisations = new Map(
    accounts.map((id, at) => [id, { ...page, name: `Ada Works ${at}`, verifiedAt: 1 }]),
  );
  const memory = memoryApi({ profiles, organisations }, { pageSize: 2 });
  await open(<ExploreScreen api={memory.api} />);
  return memory;
}

const rows = () =>
  [...document.querySelectorAll('[data-testid="search-results"] a')].map((row) => row.textContent);
/** The rows inside the element that holds focus: one row, when focus is on a row. */
const focused = () =>
  [...(document.activeElement?.querySelectorAll("a") ?? [])].map((row) => row.textContent);

it("moves focus to the first new row after Show more, and to the last row when a page brings none", async () => {
  const memory = await openExplore();
  await type("ada");
  await press(en["search.go"]);
  const shown = rows();
  expect(shown).toHaveLength(2);
  // The hub repeats an account of the first page and says there is more.
  memory.queue("searchProfiles", {
    ok: true,
    value: { profiles: [profileOf("b".repeat(32), "ada.0", "Ada 0")], nextCursor: "2" },
  });
  await press(en["search.showMore"]);
  expect(rows()).toEqual(shown);
  expect(focused()).toEqual([shown[1]]);
  await press(en["search.showMore"]);
  expect(rows()).toHaveLength(3);
  expect(focused()).toEqual([rows()[2]]);
  await press(en["organisations.more"]);
  expect(focused()).toEqual([expect.stringContaining("Ada Works 2")]);
});

it("keeps the field and the pressed control on the page, with focus, while a search or a new sort runs", async () => {
  const memory = await openExplore();
  const field = document.querySelector("input");
  const go = button(en["search.go"]);
  await type("ada");
  for (const name of [en["search.go"], en["search.sortHandle"]]) {
    const slow = deferred<{ ok: false; problem: { kind: "unreachable" } }>();
    if (name !== en["search.go"]) memory.queue("searchProfiles", slow.promise);
    await press(name);
    expect(document.activeElement).toBe(button(name));
    if (name === en["search.go"]) continue;
    expect(document.querySelector('[data-testid="search-loading"]')).not.toBeNull();
    await act(async () => slow.resolve({ ok: false, problem: { kind: "unreachable" } }));
    expect(document.activeElement).toBe(button(name));
  }
  await type("");
  expect(document.querySelector("input") === field && button(en["search.go"]) === go).toBe(true);
});

it("moves focus on the footprint to the first new day after Show more", async () => {
  const days = [15, 10].map((day) => ({
    id: `2026-12-${day}`,
    day: { year: 2026, month: 12, day },
    storedByteSeconds: 0n,
    servedBytes: 0n,
  }));
  await open(
    <FootprintScreen
      costs={new CostStore(async () => ({ ok: false, problem: { kind: "unreachable" } }))}
      readNode={async () => ({ ok: true, value: null })}
      read={async (before) => ({
        ok: true,
        value: {
          items: days.slice(before === null ? 0 : 1, before === null ? 1 : 2),
          nextCursor: before === null ? "2026-12-15" : null,
        },
      })}
    />,
  );
  await press(en["footprint.more"]);
  expect(document.activeElement?.getAttribute("data-testid")).toBe("footprint-day-2026-12-10");
});
