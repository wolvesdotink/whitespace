// The story writer with react-native-web in a DOM, where focus is the
// browser's: opening on a story kept after a lost answer moves no focus.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { endStores, storesFor } from "../state/accountStores";
import { storedFlag } from "../stories/publishedHere";
import { StoryWriter } from "../stories/StoryWriter";
import { memoryApi, refused } from "../testing/memoryApi";
import { PHONE } from "../testing/screens";

// The package has no @types/react-dom, so this names the two calls it uses.
type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

it("opens on a story kept after a lost answer without moving focus", async () => {
  const memory = memoryApi();
  memory.queue("publishStory", refused({ kind: "unreachable" }));
  const { storyDraft } = storesFor(memory.api);
  storyDraft.setText("Fog over the bay.");
  await storyDraft.publish(null, storedFlag(undefined));
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const routes = {
    index: () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={MESSAGES.en}>
          <ThemeProvider>
            <StoryWriter api={memory.api} />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
  };
  await act(async () => root.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
  expect(document.querySelector('[data-testid="story-unanswered"]')).not.toBeNull();
  expect(document.activeElement).toBe(document.body);
  await act(async () => root.unmount());
  container.remove();
  endStores(memory.api);
});
