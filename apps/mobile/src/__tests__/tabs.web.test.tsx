// Runs the app's tab navigator with react-native-web in a DOM, so the tab
// and panel relationship is checked as a browser sees it.

import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ReactNode } from "react";
import { ROUTES } from "../testing/routes";

jest.mock("expo-localization", () => ({
  useLocales: () => [{ languageTag: "en-US" }],
}));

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

async function renderApp(url = "/") {
  // Loads the routes at once, as renderRouter does.
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () => root?.render(<ExpoRoot context={getMockContext(ROUTES)} location={url} />));
}

const tabs = () => Array.from(document.querySelectorAll<HTMLElement>('[role="tab"]'));

function tab(label: string) {
  const found = tabs().find((t) => t.getAttribute("aria-label") === label);
  if (found === undefined) throw new Error(`No tab ${label}`);
  return found;
}

/**
 * Whether the element or an ancestor hides it from screen readers. The
 * navigator marks a screen that is not focused `inert`, which takes it out
 * of the accessibility tree and the focus order.
 */
function hidden(element: Element) {
  for (let node: Element | null = element; node !== null; node = node.parentElement) {
    if (node.hasAttribute("inert") || node.hasAttribute("hidden")) return true;
    if (node.getAttribute("aria-hidden") === "true") return true;
    if (getComputedStyle(node).display === "none") return true;
  }
  return false;
}

/** The panels a screen reader can reach. */
const visiblePanels = () =>
  Array.from(document.querySelectorAll('[role="tabpanel"]')).filter((panel) => !hidden(panel));

function expectNoDanglingReferences() {
  for (const t of tabs()) {
    const controls = t.getAttribute("aria-controls");
    if (controls !== null) {
      expect({ tab: t.id, controls: document.getElementById(controls)?.id }).toEqual({
        tab: t.id,
        controls,
      });
    }
  }
  for (const panel of document.querySelectorAll('[role="tabpanel"]')) {
    const labelledBy = panel.getAttribute("aria-labelledby") ?? "";
    expect(document.getElementById(labelledBy)?.getAttribute("role")).toBe("tab");
  }
}

describe("tab panels on the web", () => {
  it("gives every tab a unique id", async () => {
    await renderApp();
    const ids = tabs().map((t) => t.id);
    expect(ids).toHaveLength(5);
    expect(ids.every((id) => id !== "")).toBe(true);
    expect(new Set(ids).size).toBe(5);
  });

  it.each(["Explore", "Create", "Messages", "Profile", "Home"])(
    "relates the %s tab to its panel after it opens",
    async (label) => {
      await renderApp(label === "Home" ? "/explore" : "/");
      await act(async () => tab(label).click());
      const selected = tab(label);
      expect(selected.getAttribute("aria-selected")).toBe("true");

      const controls = selected.getAttribute("aria-controls");
      expect(controls).not.toBeNull();
      const panel = document.getElementById(controls ?? "");
      expect(panel?.getAttribute("role")).toBe("tabpanel");
      expect(panel?.getAttribute("aria-labelledby")).toBe(selected.id);

      // Only the selected tab's panel is exposed. The panel of the tab that
      // was open before stays mounted but hidden.
      expect(visiblePanels()).toEqual([panel]);
      expect(document.querySelectorAll('[role="tabpanel"]')).toHaveLength(2);
      expectNoDanglingReferences();
    },
  );

  it("makes the selected panel a focus stop and leaves the others inert", async () => {
    await renderApp();
    // Explore holds text only, so the panel is all a keyboard user can reach.
    await act(async () => tab("Explore").click());
    const panel = document.getElementById(tab("Explore").getAttribute("aria-controls") ?? "");
    expect(panel?.getAttribute("tabindex")).toBe("0");
    expect(panel?.querySelector('a[href], button, input, [role="button"]')).toBeNull();
    await act(async () => panel?.focus());
    expect(document.activeElement).toBe(panel);

    // The panel of the tab that was open before is out of the focus order.
    // Assert the navigator sets `inert`, because `aria-hidden` alone leaves
    // the panel in the tab order.
    const before = document.getElementById(tab("Home").getAttribute("aria-controls") ?? "");
    expect(before).not.toBeNull();
    expect(before?.closest("[inert]")).not.toBeNull();
    expect(panel?.closest("[inert]")).toBeNull();
  });

  it("names no panel for a tab whose screen has not loaded", async () => {
    await renderApp();
    expect(tabs().map((t) => t.hasAttribute("aria-controls"))).toEqual([
      true,
      false,
      false,
      false,
      false,
    ]);
    expectNoDanglingReferences();
  });
});
