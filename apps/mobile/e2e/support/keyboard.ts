// Moving through a page with the keyboard alone.

import { expect, type Page } from "@playwright/test";

export interface Focused {
  /** The role and accessible name, such as `button "Continue"`. */
  readonly label: string;
  /** Whether the element shows a focus indicator: an outline or a box shadow. */
  readonly visible: boolean;
}

/** The focused element, described. `null` when focus is on the page itself. */
export async function focused(page: Page): Promise<Focused | null> {
  return page.evaluate(() => {
    const element = document.activeElement as HTMLElement | null;
    if (element === null || element === document.body) return null;
    const role =
      element.getAttribute("role") ??
      (element.tagName === "INPUT" || element.tagName === "TEXTAREA"
        ? "textbox"
        : element.tagName.toLowerCase());
    const name =
      element.getAttribute("aria-label") ?? element.textContent?.trim().slice(0, 60) ?? "";
    const style = getComputedStyle(element);
    const outline = style.outlineStyle !== "none" && Number.parseFloat(style.outlineWidth) > 0;
    const shadow = style.boxShadow !== "none" && style.boxShadow !== "";
    return { label: `${role} "${name}"`, visible: outline || shadow };
  });
}

/**
 * Presses Tab until the focused element's label matches `target`, checking
 * that every element on the way shows that it has focus. Fails with the
 * labels it passed, so a missing control is easy to see.
 */
export async function tabTo(page: Page, target: RegExp, limit = 25): Promise<string[]> {
  const passed: string[] = [];
  for (let i = 0; i < limit; i++) {
    await page.keyboard.press("Tab");
    const now = await focused(page);
    if (now === null) {
      passed.push("(page)");
      continue;
    }
    passed.push(now.label);
    expect(now.visible, `focus is not visible on ${now.label}`).toBe(true);
    if (target.test(now.label)) return passed;
  }
  throw new Error(
    `Tab did not reach ${target} within ${limit} presses. It passed: ${passed.join(", ")}`,
  );
}
