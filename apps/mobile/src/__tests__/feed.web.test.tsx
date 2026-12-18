// Runs the feed with react-native-web in a DOM. A browser opens a link on
// Enter only when it is an anchor with an address, so the byline must be one.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ComponentType, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { Text } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { FeedScreen } from "../feed/FeedScreen";
import { isolate } from "../i18n/isolate";
import { memoryApi, profileOf, textPost } from "../testing/memoryApi";
import { PHONE } from "../testing/screens";

// The package has no @types/react-dom, so this names the two calls it uses.
type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const en = MESSAGES.en;
const ADA = "a".repeat(32);

let root: Root | null = null;
let container: HTMLElement | null = null;

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  root = null;
  container = null;
});

function wrap(Screen: ComponentType): ComponentType {
  return () => (
    <SafeAreaProvider initialMetrics={PHONE}>
      <IntlProvider locale="en" messages={en}>
        <ThemeProvider>
          <Screen />
        </ThemeProvider>
      </IntlProvider>
    </SafeAreaProvider>
  );
}

/** The element with the accessible name `label`, once the screen shows it. */
async function findByLabel(label: string): Promise<HTMLElement> {
  // Each round lets the memory API's answers and the renders they cause settle.
  for (let round = 0; round < 20; round += 1) {
    const found = document.querySelector<HTMLElement>(`[aria-label="${label}"]`);
    if (found !== null) return found;
    await act(async () => {});
  }
  throw new Error(`Nothing is named ${label}`);
}

it("makes the byline an anchor with the author's page as its address", async () => {
  const memory = memoryApi({
    profiles: new Map([[ADA, profileOf(ADA, "ada", "Ada")]]),
    posts: new Map([[ADA, [textPost("a1", ADA, "Morning light.", 1_800_000_300)]]]),
    following: [ADA],
  });
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const routes = {
    index: wrap(() => <FeedScreen api={memory.api} />),
    "u/[handle]": () => <Text>page</Text>,
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
  const byline = await findByLabel(
    en["feed.openAuthor"].replace("{name}", isolate("Ada")).replace("{handle}", isolate("ada")),
  );
  expect(byline.tagName).toBe("A");
  expect(byline.getAttribute("href")).toBe(`/u/ada?account=${ADA}`);
});
