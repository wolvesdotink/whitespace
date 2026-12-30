import { expect, test } from "@playwright/test";
import { MESSAGES } from "@whitespace/i18n";
import { BOARD_NAMES, NOW } from "./names";

const { WS_PICTURES_URL } = process.env;

/** Between them: both widths, both colour schemes, both directions and both languages. */
const LOOKS = [
  { width: 360, scheme: "light", direction: "ltr", locale: "de" },
  { width: 360, scheme: "dark", direction: "rtl", locale: "en" },
  { width: 195, scheme: "dark", direction: "ltr", locale: "de" },
] as const;

/** What a screen says while it reads. A field on `parts` says that a copy is made, for good. */
const waits = (locale: keyof typeof MESSAGES) => {
  const { "compose.photo.making": _, ...others } = MESSAGES[locale];
  return Object.values(others).filter((text) => text.endsWith("…"));
};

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
      // Every board is taller than this window, so it is drawn once something
      // scrolls: the page's own list or screen. It is complete once no line
      // says any more that something is read.
      const scroller = await page.waitForFunction((waiting) => {
        const all = Array.from(document.querySelectorAll("#root *"));
        if (all.some((element) => waiting.includes(element.textContent))) return null;
        return all.find(
          (element) =>
            getComputedStyle(element).overflowY === "auto" &&
            element.scrollHeight > element.clientHeight,
        );
      }, waits(look.locale));
      // The window grows until that holds all it has, so one picture shows the
      // whole board.
      const hidden = () =>
        scroller.evaluate((it) => (it == null ? 0 : it.scrollHeight - it.clientHeight));
      let height = 780;
      for (let more = await hidden(); more > 0; more = await hidden()) {
        height += more;
        await page.setViewportSize({ width, height });
      }
      // Of a row that scrolls, Chromium keeps the smoothed edges from before the
      // window grew in one run and not in the next. Now it draws all anew.
      await page.evaluate(() => {
        document.body.style.display = "none";
        document.body.getBoundingClientRect();
        document.body.style.display = "";
      });
      await expect(page).toHaveScreenshot(`${name}.png`);
      expect(errors).toEqual([]);
    });
  }
}
