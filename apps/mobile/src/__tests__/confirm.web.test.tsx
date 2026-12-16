// Runs the confirmation with react-native-web in a DOM, where focus is the
// browser's: a question that leaves under focus must not drop it to the page.

import { MESSAGES } from "@whitespace/i18n";
import { PillButton, ThemeProvider } from "@whitespace/ui";
import { act, type ReactNode } from "react";
import { IntlProvider } from "react-intl";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Confirm, useConfirmation } from "../onboarding/Confirm";

// The package has no @types/react-dom, so this names the two calls it uses.
type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

const PHONE = {
  frame: { x: 0, y: 0, width: 360, height: 780 },
  insets: { top: 0, right: 0, bottom: 0, left: 0 },
};

let root: Root | null = null;
let container: HTMLElement | null = null;

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  root = null;
  container = null;
});

/** A button that asks about `subject`, as the pending and signed-out screens do. */
function Asking({ subject }: { subject: number }) {
  const { confirming, ask, cancel, trigger } = useConfirmation(subject);
  return confirming ? (
    <Confirm
      question={`Start over after ${subject} attempts?`}
      confirmLabel="Start over"
      cancelLabel="Cancel"
      onConfirm={() => {}}
      onCancel={cancel}
    />
  ) : (
    <PillButton ref={trigger} label="Start over" onPress={ask} />
  );
}

async function show(subject: number) {
  await act(async () =>
    root?.render(
      <SafeAreaProvider initialMetrics={PHONE}>
        <IntlProvider locale="en" messages={MESSAGES.en}>
          <ThemeProvider scheme="light">
            <Asking subject={subject} />
          </ThemeProvider>
        </IntlProvider>
      </SafeAreaProvider>,
    ),
  );
}

function button(name: string): HTMLElement {
  const found = Array.from(document.querySelectorAll<HTMLElement>('[role="button"]')).find(
    (element) => element.textContent === name,
  );
  if (found === undefined) throw new Error(`No button ${name}`);
  return found;
}

it("gives focus back to the button that asked when the question closes because its subject changed", async () => {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await show(1);
  await act(async () => button("Start over").click());
  const question = document.querySelector('[data-testid="confirm-question"]');
  expect(document.activeElement).toBe(question);

  await show(2);
  expect(document.querySelector('[data-testid="confirm-question"]')).toBeNull();
  expect(document.activeElement).toBe(button("Start over"));
});

it("leaves focus where the person moved it when the question closes", async () => {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  const elsewhere = document.createElement("input");
  document.body.append(elsewhere);
  await show(1);
  await act(async () => button("Start over").click());
  elsewhere.focus();

  await show(2);
  expect(document.activeElement).toBe(elsewhere);
  elsewhere.remove();
});
