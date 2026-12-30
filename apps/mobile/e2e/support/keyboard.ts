// Moving through a page with the keyboard alone, and proving that focus
// shows wherever it lands.

import { expect, type Page } from "@playwright/test";

export interface Focused {
  /** The role and accessible name, such as `button "Continue"`. */
  readonly label: string;
  /**
   * Why focus does not show, or `null` when it does: focused, the element
   * has a drawn outline (a style other than `none`, a width above 0 and a
   * colour that is not transparent) or a box shadow, and it differs from
   * the element's own unfocused outline or box shadow.
   */
  readonly hidden: string | null;
}

/** What shows focus on an element. */
interface Look {
  readonly outline: string;
  readonly drawn: boolean;
  readonly shadow: string;
}

declare global {
  interface Window {
    /** Each element's look as it was last seen unfocused, kept by `focusedAfterMove`. */
    __wsUnfocused?: WeakMap<Element, Look>;
    /** The edges drawn round each element while focus was not in it, kept the same way. */
    __wsEdges?: WeakMap<Element, string>;
  }
}

/**
 * Records the style of every element but the focused one, as each looked
 * unfocused, and describes the focused element. `null` when focus is on the
 * page itself.
 */
async function focusedAfterMove(page: Page): Promise<Focused | null> {
  return page.evaluate(() => {
    window.__wsUnfocused ??= new WeakMap();
    const looks = window.__wsUnfocused;
    // A computed colour has an alpha only when it is below 1:
    // `rgba(0, 0, 0, 0)`, or `color(srgb 0 0 0 / 0)` and the like.
    // `transparent` computes to the first.
    const transparent = (color: string) => {
      const alpha = /^rgba\(.*,\s*([\d.]+)\)$/.exec(color) ?? /\/\s*([\d.]+)\)$/.exec(color);
      return alpha !== null && Number(alpha[1]) === 0;
    };
    const look = (element: Element): Look => {
      const s = getComputedStyle(element);
      return {
        outline: `${s.outlineStyle} ${s.outlineWidth} ${s.outlineColor} ${s.outlineOffset}`,
        drawn:
          s.outlineStyle !== "none" &&
          Number.parseFloat(s.outlineWidth) > 0 &&
          !transparent(s.outlineColor),
        shadow: s.boxShadow,
      };
    };
    window.__wsEdges ??= new WeakMap();
    const edges = window.__wsEdges;
    const edge = (element: Element) => {
      const s = getComputedStyle(element);
      return (["Top", "Right", "Bottom", "Left"] as const)
        .filter((side) => Number.parseFloat(s[`border${side}Width`]) > 0)
        .map((side) => s[`border${side}Color`])
        .filter((color) => !transparent(color))
        .join(" ");
    };
    const active = document.activeElement;
    for (const element of Array.from(document.querySelectorAll("body *"))) {
      if (element !== active) looks.set(element, look(element));
      if (!element.contains(active)) edges.set(element, edge(element));
    }
    // A text field can stand in a shape that is part of it, and that gets an edge for both.
    const shapeShows = (element: Element) => {
      if (element.tagName !== "INPUT" && element.tagName !== "TEXTAREA") return false;
      const around = [element.parentElement, element.parentElement?.parentElement];
      return around.some((shape) => {
        return shape && edges.get(shape) === "" && edge(shape) !== "";
      });
    };
    if (active === null || active === document.body || active === document.documentElement) {
      return null;
    }
    const role =
      active.getAttribute("role") ??
      (active.tagName === "INPUT" || active.tagName === "TEXTAREA"
        ? "textbox"
        : active.tagName.toLowerCase());
    const name = active.getAttribute("aria-label") ?? active.textContent?.trim().slice(0, 60) ?? "";
    const label = `${role} "${name}"`;
    const before = looks.get(active);
    const now = look(active);
    let hidden: string | null = null;
    if (before === undefined) {
      hidden =
        "it was never seen unfocused: it appeared after the walk began, so wait for the screen first";
    } else if (
      !(now.drawn && now.outline !== before.outline) &&
      !(now.shadow !== "none" && now.shadow !== before.shadow) &&
      !shapeShows(active)
    ) {
      hidden = "focused, it gains no drawn outline and no box shadow";
    }
    return { label, hidden };
  });
}

/** Presses Tab and checks that focus shows where it lands. */
async function tab(page: Page): Promise<Focused | null> {
  await page.keyboard.press("Tab");
  const now = await focusedAfterMove(page);
  if (now !== null) expect(now.hidden, `focus does not show on ${now.label}`).toBeNull();
  return now;
}

/**
 * Presses Tab until the focused element's label matches `target`, checking
 * that focus shows at every stop on the way. Fails with the labels it
 * passed, so a missing control is easy to see.
 */
export async function tabTo(page: Page, target: RegExp, limit = 25): Promise<void> {
  await focusedAfterMove(page);
  const passed: string[] = [];
  for (let i = 0; i < limit; i++) {
    const now = await tab(page);
    passed.push(now?.label ?? "(page)");
    if (now !== null && target.test(now.label)) return;
  }
  throw new Error(
    `Tab did not reach ${target} within ${limit} presses. It passed: ${passed.join(", ")}`,
  );
}

/** Roles of controls a person operates. */
const CONTROL_ROLES = new Set([
  "button",
  "checkbox",
  "combobox",
  "link",
  "menuitem",
  "radio",
  "searchbox",
  "slider",
  "spinbutton",
  "switch",
  "tab",
  "textbox",
]);

interface AxNode {
  readonly id: number;
  readonly label: string;
  readonly role: string;
  readonly focused: boolean;
  readonly control: boolean;
}

function axValue(value: unknown): unknown {
  return typeof value === "object" && value !== null && "value" in value ? value.value : undefined;
}

/** The page's accessibility tree as Chromium reports it, reduced to what the walk needs. */
async function axNodes(page: Page): Promise<AxNode[]> {
  const cdp = await page.context().newCDPSession(page);
  try {
    const { nodes } = await cdp.send("Accessibility.getFullAXTree");
    return nodes.flatMap((node) => {
      if (node.ignored || node.backendDOMNodeId === undefined) return [];
      const role = String(axValue(node.role) ?? "");
      const name = String(axValue(node.name) ?? "");
      const property = (key: string) =>
        axValue(node.properties?.find((entry) => entry.name === key)?.value) === true;
      return [
        {
          id: node.backendDOMNodeId,
          role,
          label: `${role} "${name}"`,
          focused: property("focused") && role !== "RootWebArea",
          control: CONTROL_ROLES.has(role) && !property("disabled"),
        },
      ];
    });
  } finally {
    await cdp.detach();
  }
}

/**
 * Tabs through every stop of the screen until focus comes back to the first
 * one. Call it once the screen shows all its controls. It checks that:
 *
 * - every enabled control the accessibility tree reports before the walk,
 *   and still after it, was reached; the tabs of a tab list count as one
 *   control, since the list is one stop and the arrow keys move within it;
 * - focus shows at every stop: a drawn outline or a box shadow that the
 *   element does not have unfocused.
 *
 * `limit` only ends a walk that never comes back. Explore holds the posts of
 * every spec that ran before, so it is far above the stops of any screen.
 *
 * Returns the labels of the stops in order.
 */
export async function walkScreen(page: Page, screen: string, limit = 300): Promise<string[]> {
  const controls = (await axNodes(page)).filter((node) => node.control);
  const key = (node: AxNode) => (node.role === "tab" ? "tablist" : String(node.id));
  const expected = new Map(controls.map((node) => [key(node), node.label]));
  await focusedAfterMove(page);
  const stops: AxNode[] = [];
  for (let i = 0; ; i++) {
    expect(i, `focus did not come back to the first stop on ${screen}`).toBeLessThan(limit);
    const dom = await tab(page);
    if (dom === null) continue;
    const node = (await axNodes(page)).find((candidate) => candidate.focused);
    if (node === undefined) throw new Error(`No focused node in the tree at ${dom.label}`);
    if (stops[0]?.id === node.id) break;
    stops.push(node);
  }
  const reached = new Set(stops.map(key));
  // A list that reads its next page as the walk nears its end takes its
  // "Show more" button away: only a control that is still there was missed.
  const left = new Set((await axNodes(page)).filter((node) => node.control).map(key));
  const missed = [...expected]
    .filter(([id]) => left.has(id) && !reached.has(id))
    .map(([, label]) => label);
  expect(missed, `controls on ${screen} that Tab never reached`).toEqual([]);
  return stops.map((node) => node.label);
}
