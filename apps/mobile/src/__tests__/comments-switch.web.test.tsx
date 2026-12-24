// The author's choice of who can comment with react-native-web in a DOM, where focus
// is the browser's: it stays on the pressed choice, also after a retry.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { CommentsScreen } from "../comments/CommentsScreen";
import { memoryApi, OWN, refused, textPost } from "../testing/memoryApi";
import { PHONE } from "../testing/screens";

// The package has no @types/react-dom, so this names the two calls it uses.
type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const en = MESSAGES.en;
const POST = `01${"0".repeat(63)}1`;

function button(name: string): HTMLElement {
  const found = Array.from(document.querySelectorAll<HTMLElement>('[role="button"]')).find(
    (element) => element.textContent === name,
  );
  if (found === undefined) throw new Error(`No button ${name}`);
  return found;
}

/** Presses the button. It is disabled while the request runs, which takes its focus in a browser and not in jsdom. */
async function press(name: string) {
  const pressed = button(name);
  await act(async () => pressed.focus());
  await act(async () => {
    pressed.click();
    pressed.blur();
  });
}

it("keeps focus on the pressed choice when the hub refuses and when the retry succeeds", async () => {
  const { api, queue } = memoryApi({
    posts: new Map([[OWN, [textPost(POST, OWN, "My own post.", 1_800_000_100)]]]),
  });
  queue("setCommentsFrom", refused({ kind: "unreachable" }));
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  const container = document.createElement("div");
  document.body.append(container);
  const root = createRoot(container);
  const routes = {
    index: () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={en}>
          <ThemeProvider>
            <CommentsScreen api={api} post={POST} author={OWN} />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
  };
  await act(async () => root.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
  expect(document.activeElement).toBe(document.body);

  await press(en["comments.fromFollowers"]);
  expect(document.activeElement).toBe(button(en["comments.fromFollowers"]));
  await press(en["common.tryAgain"]);
  expect(document.activeElement).toBe(button(en["comments.fromFollowers"]));

  await act(async () => root.unmount());
  container.remove();
});
