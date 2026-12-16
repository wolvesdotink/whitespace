// Checks that apply to any screen.

import AxeBuilder from "@axe-core/playwright";
import { expect, type Page } from "@playwright/test";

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
export const KNOWN_DEFECTS: readonly { rule: string; target: string; tracked: string }[] = [
  {
    rule: "autocomplete-valid",
    target: '[data-testid="profile-handle"]',
    tracked: "accessibility.e2e.ts: the handle field sets autocomplete username-new",
  },
  {
    rule: "aria-required-children",
    target: '[role="list"]:has([data-testid="story-own"])',
    tracked: "accessibility.e2e.ts: the stories row is a list without list items",
  },
];

export interface Violation {
  readonly rule: string;
  readonly impact: string;
  readonly help: string;
  readonly nodes: string[];
}

/** The serious and critical violations of WCAG 2.2 A and AA that axe finds on the page. */
export async function seriousViolations(page: Page, include?: string): Promise<Violation[]> {
  let builder = new AxeBuilder({ page })
    .withTags(["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"])
    .disableRules(AXE_EXCLUSIONS.map(({ rule }) => rule));
  if (include !== undefined) builder = builder.include(include);
  const results = await builder.analyze();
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

/**
 * Fails if the page or any vertical scroller on it is wider than its box,
 * which would cut text off or scroll sideways on a phone.
 */
export async function expectNoHorizontalOverflow(page: Page, screen: string): Promise<void> {
  const overflowing = await page.evaluate(() => {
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
  expect(overflowing, `horizontal overflow on ${screen}`).toEqual([]);
}
