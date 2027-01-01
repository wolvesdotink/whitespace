// Runs the app's tab navigator with react-native-web in a DOM, so the tab
// and panel relationship is checked as a browser sees it.

import { MemorySecretStore } from "@whitespace/crypto";
import { MemoryMessageStore } from "@whitespace/crypto/message-store";
import { ExpoRoot } from "expo-router";
import { getMockContext } from "expo-router/build/testing-library/mock-config";
import { act, type ComponentType, type PropsWithChildren, type ReactNode } from "react";
import { storedDismissed } from "../devices/devices";
import { storedTakeover } from "../devices/takeover";
import { storedAddress } from "../email/known";
import { storedFeedSeen } from "../feed/rules";
import { storedPayment } from "../money/api";
import { storedSeen } from "../notifications/seen";
import { storedKnown } from "../passkeys/known";
import { storedWish } from "../passkeys/wish";
import { storedPushChoice } from "../push/push";
import type { SessionEnvironment } from "../session/environment-types";
import { memoryProgress } from "../session/progress";
import { SessionEnvironmentContext } from "../session/SessionProvider";
import { storedNodes } from "../state/nodeChoices";
import { storedQuality } from "../state/quality";
import { storedOpened } from "../stories/opened";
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

async function renderApp(url = "/", wrapper?: ComponentType<PropsWithChildren>) {
  // Loads the routes at once, as renderRouter does.
  process.env.EXPO_ROUTER_IMPORT_MODE = "sync";
  container = document.createElement("div");
  document.body.append(container);
  root = createRoot(container);
  await act(async () =>
    root?.render(
      <ExpoRoot
        context={getMockContext(ROUTES)}
        location={url}
        {...(wrapper !== undefined && { wrapper })}
      />,
    ),
  );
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

/**
 * Whether a browser leaves `element` out of the focus order because it or an
 * ancestor is inert, hidden or not rendered. `aria-hidden` does not do that:
 * a browser still moves focus to an element it hides from screen readers.
 */
function unfocusable(element: Element) {
  for (let node: Element | null = element; node !== null; node = node.parentElement) {
    if (node.hasAttribute("inert") || node.hasAttribute("hidden")) return true;
    if (getComputedStyle(node).display === "none") return true;
  }
  return false;
}

/**
 * Presses Tab as a browser would: focus moves to the next element in the
 * sequential focus order, which is document order for elements with a
 * tabindex of 0 or that take focus by themselves. jsdom does not move focus
 * on a Tab key, so this follows the HTML rules for the elements this app
 * renders. No element here sets a positive tabindex. Returns the element
 * that took focus, or null when focus would leave the page.
 */
function pressTab(): HTMLElement | null {
  const focusable = Array.from(
    document.querySelectorAll<HTMLElement>("[tabindex], a[href], button, input, select, textarea"),
  ).filter((element) => {
    if (element.tabIndex < 0 || unfocusable(element)) return false;
    return !(element as HTMLButtonElement).disabled;
  });
  const active = document.activeElement;
  const next = focusable.find(
    (element) =>
      active !== null &&
      active !== element &&
      (active.compareDocumentPosition(element) & Node.DOCUMENT_POSITION_FOLLOWING) !== 0 &&
      !active.contains(element),
  );
  if (next === undefined) return null;
  next.focus();
  // The element must really take focus, or the stand-in said too much.
  expect(document.activeElement).toBe(next);
  return next;
}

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
    expect(ids).toHaveLength(4);
    expect(ids.every((id) => id !== "")).toBe(true);
    expect(new Set(ids).size).toBe(4);
  });

  it.each(["Explore", "Home"])("relates the %s tab to its panel after it opens", async (label) => {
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
  });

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

  // The tabs pattern of WAI-ARIA: Tab from the selected tab goes into its
  // panel. The bar sits at the bottom of the screen, but it comes before the
  // panels in the document, so the focus order follows the pattern.
  it.each(["Home", "Explore"])(
    "moves focus from the selected %s tab into its panel on Tab",
    async (label) => {
      await renderApp();
      await act(async () => tab(label).click());
      const selected = tab(label);
      await act(async () => selected.focus());
      expect(document.activeElement).toBe(selected);
      const panel = document.getElementById(selected.getAttribute("aria-controls") ?? "");
      expect(panel).not.toBeNull();
      const next = await act(async () => pressTab());
      expect(next).not.toBeNull();
      expect(next === panel || panel?.contains(next ?? null)).toBe(true);
    },
  );

  it("puts the tab list before the panels in the document and the bar at the bottom", async () => {
    await renderApp();
    const list = document.querySelector('[role="tablist"]');
    const panel = document.querySelector('[role="tabpanel"]');
    expect(list).not.toBeNull();
    expect(panel).not.toBeNull();
    expect(
      (list?.compareDocumentPosition(panel as Node) ?? 0) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).not.toBe(0);
    // react-native-web writes styles as classes, which jsdom resolves.
    const bar = document.querySelector('[data-testid="tab-bar"]');
    expect(bar).not.toBeNull();
    const style = getComputedStyle(bar as Element);
    expect(style.position).toBe("absolute");
    expect(style.bottom).toBe("0px");
    expect(Number(style.zIndex)).toBeGreaterThan(0);
  });

  it("names no panel for a tab whose screen has not loaded", async () => {
    await renderApp();
    expect(tabs().map((t) => t.hasAttribute("aria-controls"))).toEqual([true, false, false, false]);
    expectNoDanglingReferences();
  });
});

describe("the cover while the session loads", () => {
  it("takes every element behind it out of the focus order, and puts them back after", async () => {
    // The client core takes its time to arrive.
    let fail = (_: Error) => {};
    const arriving = new Promise<never>((_, reject) => {
      fail = reject;
    });
    const environment: SessionEnvironment = {
      kind: "available",
      loadCore: () => arriving,
      store: {
        get: async () => null,
        set: async () => {},
        delete: async () => {},
        replace: async () => false,
      },
      messages: new MemoryMessageStore(),
      archive: new MemorySecretStore(),
      progress: memoryProgress(),
      opened: storedOpened(undefined),
      seen: storedSeen(undefined),
      feedSeen: storedFeedSeen(undefined),
      nodes: storedNodes(undefined),
      quality: storedQuality(undefined),
      dismissed: storedDismissed(undefined),
      knownPasskeys: storedKnown(undefined),
      knownAddress: storedAddress(undefined),
      passkeyWish: storedWish(undefined),
      takeover: storedTakeover(undefined),
      pushChoice: storedPushChoice(undefined),
      payment: storedPayment(undefined),
      hub: {
        baseUrl: "https://hub.example",
        hubRootKey: new Uint8Array(),
        allowCleartextSigning: false,
      },
      fetch: () => Promise.reject(new TypeError("offline")),
    };
    const wrapper = ({ children }: PropsWithChildren) => (
      <SessionEnvironmentContext value={() => environment}>{children}</SessionEnvironmentContext>
    );
    await renderApp("/", wrapper);
    const cover = document.querySelector('[data-testid="session-loading"]');
    expect(cover).not.toBeNull();
    const behind = Array.from(
      document.querySelectorAll<HTMLElement>(
        "[tabindex], a[href], button, input, select, textarea",
      ),
    ).filter((element) => element.tabIndex >= 0 && !cover?.contains(element));
    // The tab bar is there, and nothing behind the cover can take focus.
    expect(behind.length).toBeGreaterThan(0);
    expect(tabs()).toHaveLength(4);
    expect(tabs().filter((element) => !unfocusable(element))).toEqual([]);
    expect(behind.filter((element) => !unfocusable(element))).toEqual([]);

    // The core does not load: the cover goes, and the tabs take focus again.
    await act(async () => fail(new Error("offline")));
    expect(document.querySelector('[data-testid="session-loading"]')).toBeNull();
    expect(tabs().filter((element) => unfocusable(element) && element.tabIndex >= 0)).toEqual([]);
    expect(unfocusable(tab("Home"))).toBe(false);
  });
});
