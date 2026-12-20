// Runs with react-native-web in a DOM. A browser opens a link on Enter only
// when it is an anchor with an address, so the link pill must be one, and a
// click on it must go through the app's router, not a page load.

import { act, type ReactNode } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { PillButton } from "../components/PillButton";
import { PHONE_METRICS } from "../test-utils";
import { ThemeProvider } from "../theme/ThemeProvider";

// The package has no @types/react-dom, so this names the two calls it uses.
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

async function show(node: ReactNode): Promise<HTMLElement> {
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () =>
    root?.render(
      <SafeAreaProvider initialMetrics={PHONE_METRICS}>
        <ThemeProvider>{node}</ThemeProvider>
      </SafeAreaProvider>,
    ),
  );
  const pill = document.querySelector<HTMLElement>('[data-testid="pill"]');
  if (pill === null) throw new Error("No pill");
  return pill;
}

/** Clicks `target`. Returns whether the click's default, the page load, was prevented. */
async function click(target: HTMLElement, init: MouseEventInit = {}): Promise<boolean> {
  let prevented = false;
  await act(async () => {
    const event = new MouseEvent("click", { bubbles: true, cancelable: true, button: 0, ...init });
    target.dispatchEvent(event);
    prevented = event.defaultPrevented;
  });
  return prevented;
}

describe("PillButton on the web", () => {
  it("is an anchor with its address when it is a link", async () => {
    const pill = await show(
      <PillButton
        testID="pill"
        role="link"
        href="/followers"
        label="Who follows you"
        onPress={() => {}}
      />,
    );
    expect(pill.tagName).toBe("A");
    expect(pill.getAttribute("href")).toBe("/followers");
    expect(pill.getAttribute("aria-label")).toBe("Who follows you");
  });

  it("goes there with the app's router instead of a page load", async () => {
    const onPress = jest.fn();
    const pill = await show(
      <PillButton
        testID="pill"
        role="link"
        href="/followers"
        label="Who follows you"
        onPress={onPress}
      />,
    );
    expect(await click(pill)).toBe(true);
    expect(onPress).toHaveBeenCalledTimes(1);
  });

  it("leaves a click with a modifier key to the browser", async () => {
    const onPress = jest.fn();
    const pill = await show(
      <PillButton
        testID="pill"
        role="link"
        href="/followers"
        label="Who follows you"
        onPress={onPress}
      />,
    );
    expect(await click(pill, { ctrlKey: true })).toBe(false);
    expect(await click(pill, { metaKey: true })).toBe(false);
    expect(await click(pill, { shiftKey: true })).toBe(false);
    expect(onPress).not.toHaveBeenCalled();
  });

  it("leaves a click with another button than the main one to the browser", async () => {
    const onPress = jest.fn();
    const pill = await show(
      <PillButton
        testID="pill"
        role="link"
        href="/followers"
        label="Who follows you"
        onPress={onPress}
      />,
    );
    expect(await click(pill, { button: 1 })).toBe(false);
    expect(onPress).not.toHaveBeenCalled();
  });

  it("gives screen readers its name, which holds the label it shows", async () => {
    const pill = await show(
      <PillButton
        testID="pill"
        label="Show entries"
        name="Show entries for October 2025"
        onPress={() => {}}
      />,
    );
    expect(pill.getAttribute("aria-label")).toBe("Show entries for October 2025");
    expect(pill.textContent).toBe("Show entries");
  });

  it("refuses a name without its label's words", async () => {
    // React reports the error of the render too.
    const quiet = jest.spyOn(console, "error").mockImplementation(() => {});
    await expect(
      show(
        <PillButton testID="pill" label="Show entries" name="October 2025" onPress={() => {}} />,
      ),
    ).rejects.toThrow("PillButton");
    quiet.mockRestore();
  });

  it("stays a button without an address when it acts in place", async () => {
    const onPress = jest.fn();
    const pill = await show(<PillButton testID="pill" label="Delete post" onPress={onPress} />);
    expect(pill.tagName).not.toBe("A");
    expect(pill.getAttribute("role")).toBe("button");
    await click(pill);
    expect(onPress).toHaveBeenCalledTimes(1);
  });
});
