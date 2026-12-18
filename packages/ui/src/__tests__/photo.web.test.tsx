// Runs with react-native-web in a DOM, where focus is real. The button of a
// photo's message goes away once it is pressed, as "Try again" does; focus
// then stays on the photo instead of falling to the page.

import { act, type ReactNode, useState } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { Photo } from "../components/Photo";
import { PHONE_METRICS } from "../test-utils";
import { ThemeProvider } from "../theme/ThemeProvider";

jest.mock("../icons/Icon", () => ({ Icon: () => null }));

type Root = { render: (node: ReactNode) => void; unmount: () => void };
const { createRoot } = jest.requireActual("react-dom/client") as {
  createRoot: (container: Element) => Root;
};

(globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }).IS_REACT_ACT_ENVIRONMENT = true;

let root: Root | null = null;
let container: HTMLElement | null = null;

afterEach(async () => {
  await act(async () => root?.unmount());
  container?.remove();
  root = null;
  container = null;
});

function Failing() {
  const [failed, setFailed] = useState(true);
  return (
    <Photo
      ratio={16 / 9}
      label="A wide view."
      {...(failed && {
        message: {
          text: "This image could not be loaded.",
          action: { label: "Try again", onPress: () => setFailed(false) },
        },
      })}
      testID="photo"
    />
  );
}

it("keeps focus on the photo when its message's button goes away", async () => {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () =>
    root?.render(
      <SafeAreaProvider initialMetrics={PHONE_METRICS}>
        <ThemeProvider>
          <Failing />
        </ThemeProvider>
      </SafeAreaProvider>,
    ),
  );
  const button = container.querySelector<HTMLElement>('[role="button"]');
  button?.focus();
  expect(document.activeElement).toBe(button);
  await act(async () => button?.click());
  expect(container.querySelector('[role="button"]')).toBeNull();
  const frame = container.querySelector('[role="img"][aria-label="A wide view."]');
  expect(frame).not.toBeNull();
  expect(document.activeElement).toBe(frame);
  // Only a press moves focus there: the frame is out of the Tab order.
  expect(frame?.getAttribute("tabindex")).toBe("-1");
});
