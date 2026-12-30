// Checks that apply to any screen.

import AxeBuilder from "@axe-core/playwright";
import { expect, type Locator, type Page } from "@playwright/test";

/**
 * Rules axe skips, each with its reason. Keep this list short: a rule goes
 * here only when the app cannot meet it for a reason outside the screen.
 */
export const AXE_EXCLUSIONS: readonly { rule: string; reason: string }[] = [];

/**
 * Violations of the app that a test pins as today's behaviour. Each names
 * the rule, the element (an axe selector) and the test that pins it, so the
 * other screens stay checked meanwhile. When that test starts to fail
 * because the defect is gone, delete it and its entry here.
 */
export const KNOWN_DEFECTS: readonly { rule: string; target: string; tracked: string }[] = [];

export interface Violation {
  readonly rule: string;
  readonly impact: string;
  readonly help: string;
  readonly nodes: string[];
}

/** The serious and critical violations of WCAG 2.2 A and AA that axe finds on the page. */
async function seriousViolations(page: Page): Promise<Violation[]> {
  const results = await new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .disableRules(AXE_EXCLUSIONS.map(({ rule }) => rule))
    .analyze();
  return results.violations
    .filter((violation) => violation.impact === "serious" || violation.impact === "critical")
    .map((violation) => ({
      rule: violation.id,
      impact: violation.impact ?? "",
      help: violation.help,
      nodes: violation.nodes.map((node) => node.target.join(" ")).slice(0, 5),
    }));
}

/**
 * Runs axe on the page and fails on every serious or critical violation of
 * WCAG 2.2 A and AA that is not a known defect, naming the rule and the
 * elements.
 */
export async function expectAccessible(page: Page, screen: string): Promise<void> {
  const found: Violation[] = [];
  for (const violation of await seriousViolations(page)) {
    const nodes: string[] = [];
    for (const node of violation.nodes) {
      const known = await Promise.all(
        KNOWN_DEFECTS.filter((defect) => defect.rule === violation.rule).map((defect) =>
          page
            .locator(node)
            .first()
            .evaluate((element, target) => element.matches(target), defect.target),
        ),
      );
      if (!known.includes(true)) nodes.push(node);
    }
    if (nodes.length > 0) found.push({ ...violation, nodes });
  }
  expect(found, `axe found serious or critical violations on ${screen}`).toEqual([]);
}

/** Waits until the photo named `name` in `scope` draws a decoded `blob:` image. */
export async function expectDrawn(page: Page, scope: string, name: string): Promise<void> {
  const photo = page.getByTestId(scope).getByRole("img", { name, exact: true });
  await expect(photo).toBeVisible({ timeout: 20_000 });
  await expect
    .poll(async () => {
      // The browser loads an image only near the viewport, and photos above
      // that appear later push this one out of it again.
      await photo.scrollIntoViewIfNeeded();
      return photo.evaluate((element) =>
        [...element.querySelectorAll("img")].some(
          (img) => img.complete && img.naturalWidth > 0 && img.src.startsWith("blob:"),
        ),
      );
    })
    .toBe(true);
}

/**
 * Fails if the page or any vertical scroller on it is wider than its box,
 * which would cut text off or scroll sideways on a phone. It asks again for a
 * while: after a change of the window the app draws the new width one frame late.
 */
export async function expectNoHorizontalOverflow(page: Page, screen: string): Promise<void> {
  const overflowing = () =>
    page.evaluate(() => {
      const found: string[] = [];
      const candidates = [
        document.documentElement,
        document.body,
        ...Array.from(document.querySelectorAll<HTMLElement>("#root *")).filter((element) => {
          const style = getComputedStyle(element);
          return ["auto", "scroll"].includes(style.overflowY) && style.display !== "none";
        }),
      ];
      for (const element of candidates) {
        if (element.clientWidth === 0) continue;
        if (element.scrollWidth > element.clientWidth + 1) {
          const id = element.getAttribute("data-testid") ?? element.tagName.toLowerCase();
          found.push(
            `${id}: scrollWidth ${element.scrollWidth} > clientWidth ${element.clientWidth}`,
          );
        }
      }
      return found;
    });
  await expect.poll(overflowing, { message: `horizontal overflow on ${screen}` }).toEqual([]);
}

/** The attributes a browser takes an element's accessible name or description from. */
const NAME_ATTRIBUTES = [
  "aria-label",
  "aria-description",
  "aria-roledescription",
  "aria-valuetext",
  "aria-placeholder",
  "placeholder",
  "title",
  "alt",
] as const;

/**
 * Everything the elements `roots` match show or say, one string per text
 * node or attribute: their text and every attribute in `NAME_ATTRIBUTES`
 * inside them, and what a field holds, hidden or not, since a screen
 * reader may read what the eye does not see. Each of `known` is taken out
 * wherever it occurs, so what is left is what the test does not expect to
 * see.
 */
async function shownText(roots: Locator, known: readonly string[]): Promise<string[]> {
  const found = await roots.evaluateAll(
    (elements, attributes) => {
      const texts: string[] = [];
      const visit = (element: Element) => {
        if (element.tagName === "SCRIPT" || element.tagName === "STYLE") return;
        for (const name of attributes) {
          const value = element.getAttribute(name);
          if (value !== null) texts.push(value);
        }
        if (element instanceof HTMLInputElement || element instanceof HTMLTextAreaElement) {
          texts.push(element.value);
          return;
        }
        for (const child of Array.from(element.childNodes)) {
          if (child.nodeType === Node.TEXT_NODE) texts.push(child.textContent ?? "");
          else if (child instanceof Element) visit(child);
        }
      };
      for (const element of elements) visit(element);
      return texts;
    },
    [...NAME_ATTRIBUTES],
  );
  // The longest first, so a text that holds a shorter one goes whole.
  const sorted = [...known].sort((a, b) => b.length - a.length);
  return found
    .map((value) => sorted.reduce((left, part) => left.split(part).join(" "), value).trim())
    .filter((value) => value !== "");
}

/**
 * Fails if any digit shows in `roots` or in an accessible name inside them,
 * or in a field, once `known` is taken out. A number such as a count of
 * followers cannot then hide in other words or only in an `aria-label`.
 */
export async function expectNoDigits(
  roots: Locator,
  what: string,
  known: readonly string[],
): Promise<void> {
  const left = await shownText(roots, known);
  expect(left.length, `${what}: nothing to check`).toBeGreaterThan(0);
  expect(
    left.filter((value) => /\p{Nd}/u.test(value)),
    `${what} shows a number`,
  ).toEqual([]);
}
