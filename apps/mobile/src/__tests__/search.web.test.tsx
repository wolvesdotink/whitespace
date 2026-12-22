// Runs the search with react-native-web in a DOM, where focus is the
// browser's: "Show more" leaves the screen while its page is read, and focus
// must land on a row instead of falling to the page's start.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { ExploreScreen } from "../explore/ExploreScreen";
import { SearchPeople } from "../people/SearchPeople";
import { deferred, memoryApi, profileOf, textPost } from "../testing/memoryApi";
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

/** Presses the button whose text is `name`, once the screen shows it, and lets the answer settle. */
async function press(name: string) {
  for (let round = 0; round < 20; round += 1) {
    const found = [...document.querySelectorAll<HTMLElement>('[role="button"]')].find(
      (element) => element.textContent === name,
    );
    if (found !== undefined) {
      // A person's press focuses the button, so focus falls to the page when the button leaves.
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

it("moves focus to the first new row after Show more, and to the last row when a page brings none", async () => {
  const accounts = ["b", "c", "d"].map((letter) => letter.repeat(32));
  const memory = memoryApi(
    {
      profiles: new Map(
        accounts.map((account, at) => [account, profileOf(account, `ada.${at}`, `Ada ${at}`)]),
      ),
    },
    { pageSize: 2 },
  );
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const routes = {
    index: () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={en}>
          <ThemeProvider>
            <SearchPeople api={memory.api} />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
  const field = document.querySelector<HTMLInputElement>("input");
  if (field === null) throw new Error("no field");
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(field, "ada");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await press(en["search.go"]);
  const rows = () =>
    [...document.querySelectorAll('[data-testid="search-results"] a')].map(
      (row) => row.textContent,
    );
  /** The rows inside the element that holds focus: one row, when focus is on a row. */
  const focused = () =>
    [...(document.activeElement?.querySelectorAll("a") ?? [])].map((row) => row.textContent);
  const shown = rows();
  expect(shown).toHaveLength(2);
  // The hub repeats an account of the first page and says there is more.
  memory.queue("searchProfiles", {
    ok: true,
    value: { profiles: [profileOf(accounts[0] ?? "", "ada.0", "Ada 0")], nextCursor: "2" },
  });
  await press(en["search.showMore"]);
  expect(rows()).toEqual(shown);
  expect(focused()).toEqual([shown[1]]);
  await press(en["search.showMore"]);
  expect(rows()).toHaveLength(3);
  expect(focused()).toEqual([rows()[2]]);
});

const B = "b".repeat(32);

it("the search field and button are the same DOM elements before, during, with results, and after clearing", async () => {
  const memory = memoryApi(
    {
      profiles: new Map([[B, profileOf(B, "ada.example", "Ada Example")]]),
      posts: new Map([[B, [textPost("01" + "b".repeat(64), B, "Post by Ada", 1_800_000_100)]]]),
    },
    { pageSize: 2 },
  );
  const slow = deferred<{
    ok: true;
    value: { profiles: Array<ReturnType<typeof profileOf>>; nextCursor: null };
  }>();
  memory.queue("searchProfiles", slow.promise);
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const routes = {
    index: () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={en}>
          <ThemeProvider>
            <ExploreScreen api={memory.api} />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
  for (let settle = 0; settle < 20; settle += 1) await act(async () => {});
  const field = document.querySelector<HTMLInputElement>("input");
  const button = [...document.querySelectorAll<HTMLElement>('[role="button"]')].find(
    (element) => element.textContent === en["search.go"],
  );
  if (field === null || button === undefined) throw new Error("no field or button");
  // Before the search: the sample is visible.
  expect(document.querySelector('[data-testid="explore-sample"]')).not.toBeNull();
  expect(field).toBe(document.querySelector("input"));
  // Type and press Search.
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(field, "ada");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
  await act(async () => {
    button.focus();
    button.click();
  });
  for (let settle = 0; settle < 5; settle += 1) await act(async () => {});
  // While the search runs: same elements, focus on the button.
  expect(document.querySelector("input")).toBe(field);
  expect(
    [...document.querySelectorAll<HTMLElement>('[role="button"]')].find(
      (element) => element.textContent === en["search.go"],
    ),
  ).toBe(button);
  expect(document.activeElement).toBe(button);
  // Resolve the search.
  await act(async () =>
    slow.resolve({
      ok: true,
      value: { profiles: [profileOf(B, "ada.example", "Ada Example")], nextCursor: null },
    }),
  );
  for (let settle = 0; settle < 10; settle += 1) await act(async () => {});
  // With results: same elements, focus still on the button.
  expect(document.querySelector("input")).toBe(field);
  expect(
    [...document.querySelectorAll<HTMLElement>('[role="button"]')].find(
      (element) => element.textContent === en["search.go"],
    ),
  ).toBe(button);
  expect(document.activeElement).toBe(button);
  // Clear the field: the sample returns without a new request.
  const before = memory.requests.filter((r) => r.startsWith("GET /posts/explore")).length;
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")?.set?.call(field, "");
    field.dispatchEvent(new Event("input", { bubbles: true }));
  });
  for (let settle = 0; settle < 10; settle += 1) await act(async () => {});
  expect(document.querySelector("input")).toBe(field);
  expect(
    [...document.querySelectorAll<HTMLElement>('[role="button"]')].find(
      (element) => element.textContent === en["search.go"],
    ),
  ).toBe(button);
  expect(memory.requests.filter((r) => r.startsWith("GET /posts/explore")).length).toBe(before);
});
