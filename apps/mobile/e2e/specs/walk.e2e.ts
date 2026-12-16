// The keyboard walk of support/keyboard.ts, on pages the test builds: it
// fails where a person using the keyboard would be stuck or lost.

import { expect, test } from "../fixtures";
import { walkScreen } from "../support/keyboard";

test("the walk fails on a control that Tab cannot reach", async ({ page }) => {
  await page.setContent('<button>First</button><div role="button" aria-label="Unreachable"></div>');
  await expect(walkScreen(page, "a built page")).rejects.toThrow(/Unreachable/);
});
