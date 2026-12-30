// The colour scheme a page shows.

import { expect, type Page } from "@playwright/test";
import { palettes } from "../../../../packages/ui/src/tokens/colors";

export type Scheme = "light" | "dark";

/** `#RRGGBB` as the browser writes it in a computed style. */
function rgb(hex: string): string {
  const match = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex);
  if (match === null) throw new Error(`Not a #RRGGBB colour: ${hex}`);
  const [, r, g, b] = match.map((part) => Number.parseInt(part, 16));
  return `rgb(${r}, ${g}, ${b})`;
}

/**
 * Switches the page's `prefers-color-scheme` to `scheme` (or back to the
 * browser profile's own with `null`) and waits until the app has drawn it:
 * no element keeps the other scheme's panel colour. Stories are a dark room in
 * both schemes, so what stands in there is left out.
 */
export async function showScheme(page: Page, scheme: Scheme | null): Promise<void> {
  await page.emulateMedia({ colorScheme: scheme });
  const shown =
    scheme ??
    (await page.evaluate(() =>
      matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light",
    ));
  const stale = rgb(palettes[shown === "dark" ? "light" : "dark"].panel);
  await expect
    .poll(
      () =>
        page.evaluate(
          (colour) =>
            Array.from(document.querySelectorAll("#root *")).filter(
              (element) =>
                getComputedStyle(element).backgroundColor === colour &&
                element.closest('[data-testid="stories"]') === null,
            ).length,
          stale,
        ),
      { message: `panels still in the other scheme after switching to ${shown}` },
    )
    .toBe(0);
}
