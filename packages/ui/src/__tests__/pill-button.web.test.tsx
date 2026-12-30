// Runs with react-native-web in a DOM. A browser opens a link on Enter only
// when it is an anchor with an address, so the link pill must be one, and a
// click on it must go through the app's router, not a page load.

import { act, type ReactNode } from "react";
import { SafeAreaProvider } from "react-native-safe-area-context";
import { PillButton } from "../components/PillButton";
import { OwnWords } from "../components/Text";
import { PHONE_METRICS } from "../test-utils";
import { ThemeProvider } from "../theme/ThemeProvider";

jest.mock("../icons/Icon", () => ({ Icon: () => null }));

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

  it("tells a site outside the app nothing, and search engines not to follow", async () => {
    const pill = await show(
      <PillButton
        testID="pill"
        role="link"
        href="https://example.org/"
        label="example.org"
        onPress={() => {}}
      />,
    );
    expect(pill.getAttribute("rel")).toBe("nofollow noopener noreferrer");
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

  it("still shows with a name that lacks its label's words, and warns in development", async () => {
    const warn = jest.spyOn(console, "warn").mockImplementation(() => {});
    try {
      const pill = await show(
        <PillButton testID="pill" label="Show entries" name="October 2025" onPress={() => {}} />,
      );
      expect(pill.textContent).toBe("Show entries");
      expect(pill.getAttribute("aria-label")).toBe("October 2025");
      expect(warn).toHaveBeenCalledWith(expect.stringContaining("Show entries"));
    } finally {
      warn.mockRestore();
    }
  });

  it("says whether it is the chosen one as pressed, and nothing when it is no toggle", async () => {
    const pill = await show(<PillButton testID="pill" label="1:1" active onPress={() => {}} />);
    expect(pill.getAttribute("aria-pressed")).toBe("true");
    await act(async () => root?.unmount());
    container?.remove();
    const plain = await show(<PillButton testID="pill" label="Post" onPress={() => {}} />);
    expect(plain.hasAttribute("aria-pressed")).toBe(false);
  });
});

test("a pill with a describing text points at it, so a screen reader reads the text after the name", async () => {
  const pill = await show(
    <PillButton testID="pill" label="Uphold" describedBy="hint-1" onPress={() => {}} />,
  );
  expect(pill.getAttribute("aria-describedby")).toBe("hint-1");
});

test("a pill that is off with a describing text stays in the tab order, says it is off and takes no press", async () => {
  const onPress = jest.fn();
  const pill = await show(
    <PillButton testID="pill" label="Uphold" disabled describedBy="hint-1" onPress={onPress} />,
  );
  // jsdom focuses a disabled button, unlike a browser, so this reads what a browser goes by.
  expect(pill.matches(":disabled")).toBe(false);
  expect(pill.tabIndex).toBe(0);
  expect(pill.getAttribute("aria-disabled")).toBe("true");
  await click(pill);
  expect(onPress).not.toHaveBeenCalled();
});

it("breaks a long word of our own with a hyphen, and never one of a name", async () => {
  const labels = ["Selbstverletzung", "Hafenkulturverein"] as const;
  const own = new Set<string>([labels[0]]);
  const hyphens: string[] = [];
  for (const label of labels) {
    const pill = await show(
      <OwnWords value={own}>
        <PillButton testID="pill" label={label} onPress={jest.fn()} />
      </OwnWords>,
    );
    const words = Array.from(pill.querySelectorAll("div")).find(
      ({ childElementCount }) => childElementCount === 0,
    );
    hyphens.push(words ? getComputedStyle(words).getPropertyValue("hyphens") : "no words");
    await act(async () => root?.unmount());
    container?.remove();
  }
  expect(hyphens).toEqual(["auto", ""]);
});
