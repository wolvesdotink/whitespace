import { expect, test } from "@playwright/test";
import { BOARD_NAMES, NOW } from "./names";

const { WS_PICTURES_URL } = process.env;

/** Between them: both widths, both colour schemes, both directions and both languages. */
const LOOKS = [
  { width: 360, scheme: "light", direction: "ltr", locale: "de" },
  { width: 360, scheme: "dark", direction: "rtl", locale: "en" },
  { width: 195, scheme: "dark", direction: "ltr", locale: "de" },
] as const;

for (const board of BOARD_NAMES) {
  for (const { width, ...look } of LOOKS) {
    const name = `${board}-${width}-${look.scheme}-${look.direction}`;
    test(name, async ({ page }) => {
      const errors: string[] = [];
      page.on("pageerror", (error) => errors.push(error.message));
      page.on("console", (line) => line.type() === "error" && errors.push(line.text()));
      await page.clock.setFixedTime(NOW * 1000);
      // A photo's height follows the height of the screen, not of the window.
      await page.addInitScript(() =>
        Object.defineProperty(window.screen, "height", { value: 780 }),
      );
      await page.setViewportSize({ width, height: 780 });
      await page.goto(`${WS_PICTURES_URL}/?${new URLSearchParams({ board, ...look })}`);
      await page.waitForLoadState("networkidle");
      await page.evaluate(() => document.fonts.ready);
      // The window grows until the page's own list or screen, the first that
      // scrolls, holds all it has, so one picture shows the whole board.
      const scroller = await page.evaluateHandle(() =>
        Array.from(document.querySelectorAll("#root div")).find(
          (element) =>
            getComputedStyle(element).overflowY === "auto" &&
            element.scrollHeight > element.clientHeight,
        ),
      );
      const hidden = () =>
        scroller.evaluate((it) => (it === undefined ? 0 : it.scrollHeight - it.clientHeight));
      let height = 780;
      for (let more = await hidden(); more > 0; more = await hidden()) {
        height += more;
        await page.setViewportSize({ width, height });
      }
      await expect(page).toHaveScreenshot(`${name}.png`);
      expect(errors).toEqual([]);
    });
  }
}
