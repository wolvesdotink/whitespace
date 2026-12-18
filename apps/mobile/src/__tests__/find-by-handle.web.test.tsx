// Runs the Explore field with react-native-web in a DOM. "Open page" is the
// field's submit, so no click, with or without a modifier key, opens a page
// past the handle check.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { Text } from "react-native";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { FindByHandle } from "../people/FindByHandle";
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

it("runs the handle check on a click with a modifier key, and opens nothing for a wrong handle", async () => {
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const routes = {
    index: () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={en}>
          <ThemeProvider>
            <FindByHandle />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
    "u/[handle]": () => <Text>An account page</Text>,
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
  const open = document.querySelector<HTMLElement>(`[aria-label="${en["find.open"]}"]`);
  if (open === null) throw new Error("No Open page");
  expect(open.getAttribute("role")).toBe("button");
  expect(open.hasAttribute("href")).toBe(false);

  // The field is empty, which the handle rules refuse.
  await act(async () => {
    open.dispatchEvent(
      new MouseEvent("click", { bubbles: true, cancelable: true, button: 0, ctrlKey: true }),
    );
  });
  expect(document.body.textContent).toContain(en["profileForm.error.handleTooShort"]);
  expect(document.body.textContent).not.toContain("An account page");
});
