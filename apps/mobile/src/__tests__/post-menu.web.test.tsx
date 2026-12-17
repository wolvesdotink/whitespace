// Runs a post's menu with react-native-web in a DOM, where focus is the
// browser's: while the deletion runs and after it fails, focus stays in the
// menu, so Escape keeps working.

import { MESSAGES } from "@whitespace/i18n";
import { ThemeProvider } from "@whitespace/ui";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { PostMenu } from "../profile/PostMenu";
import type { Problem } from "../session/problems";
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

type Answer = { ok: true } | { ok: false; problem: Problem };

/** Shows one menu whose deletion waits until the test answers it. */
async function showMenu(): Promise<{ answer: (value: Answer) => Promise<void> }> {
  let settle: (value: Answer) => void = () => {};
  const onDelete = () =>
    new Promise<Answer>((resolve) => {
      settle = resolve;
    });
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const routes = {
    index: () => (
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={en}>
          <ThemeProvider>
            <PostMenu onDelete={onDelete} />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>
    ),
  };
  await act(async () => root?.render(<ExpoRoot context={getMockContext(routes)} location="/" />));
  return { answer: (value) => act(async () => settle(value)) };
}

/** The button named `name`, the last one if there are several. */
function button(name: string): HTMLElement {
  const found = Array.from(document.querySelectorAll<HTMLElement>('[role="button"]')).filter(
    (element) => element.getAttribute("aria-label") === name,
  );
  const last = found.at(-1);
  if (last === undefined) throw new Error(`No button ${name}`);
  return last;
}

const question = () => document.querySelector('[data-testid="confirm-question"]');

async function press(element: HTMLElement): Promise<void> {
  await act(async () => {
    element.focus();
    element.click();
  });
}

async function pressEscape(): Promise<void> {
  await act(async () => {
    document.activeElement?.dispatchEvent(
      new KeyboardEvent("keydown", { key: "Escape", bubbles: true }),
    );
  });
}

it("keeps focus on the question while the deletion runs", async () => {
  await showMenu();
  await press(button(en["postMenu.label"]));
  await press(button(en["postMenu.delete"]));
  expect(document.activeElement).toBe(question());
  // The question's own "Delete post" confirms.
  await press(button(en["postMenu.delete"]));
  expect(document.activeElement).toBe(question());
});

it("puts focus on Try again when the deletion fails, so Escape closes the menu", async () => {
  const { answer } = await showMenu();
  await press(button(en["postMenu.label"]));
  await press(button(en["postMenu.delete"]));
  await press(button(en["postMenu.delete"]));
  await answer({ ok: false, problem: { kind: "unreachable" } });
  expect(document.activeElement).toBe(button(en["common.tryAgain"]));

  await pressEscape();
  expect(document.querySelector('[data-testid="post-menu"]')).toBeNull();
  expect(document.activeElement).toBe(button(en["postMenu.label"]));
});
