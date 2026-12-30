// The keyboard walk of support/keyboard.ts, on pages the test builds: it
// fails where a person using the keyboard would be stuck or lost.

import { expect, test } from "../fixtures";
import { walkScreen } from "../support/keyboard";

test("the walk fails on a control that Tab cannot reach", async ({ page }) => {
  await page.setContent('<button>First</button><div role="button" aria-label="Unreachable"></div>');
  await expect(walkScreen(page, "a built page")).rejects.toThrow(/Unreachable/);
});

test("the walk fails on focus that shows only as a change nobody can see", async ({ page }) => {
  for (const focused of [
    "outline: none; background: rgba(0, 0, 0, 0.004)",
    "outline: 2px solid transparent",
  ]) {
    await page.setContent(
      `<style>#faint { outline: none } #faint:focus { ${focused} }</style>` +
        '<button>First</button><button id="faint">Faint</button>',
    );
    await expect(walkScreen(page, focused), focused).rejects.toThrow(
      /focus does not show on button "Faint"/,
    );
  }
});

test("the walk passes a page whose focus shows as an outline or a box shadow", async ({ page }) => {
  await page.setContent(
    "<style>#ring:focus { outline: 2px solid #1a73e8 } #shadow { outline: none }" +
      " #shadow:focus { box-shadow: 0 0 0 3px #1a73e8 }</style>" +
      '<button id="ring">Ring</button><button id="shadow">Shadow</button>',
  );
  expect(await walkScreen(page, "a built page")).toEqual(['button "Ring"', 'button "Shadow"']);
});

test("the walk passes a text field whose shape gets an edge, and none whose edge was there before", async ({
  page,
}) => {
  const field = (edge: string) =>
    `<style>input { outline: none } div { border: 2px solid ${edge} }` +
    " div:focus-within { border-color: black }</style>" +
    '<button>First</button><div><input aria-label="Words"></div>';
  await page.setContent(field("transparent"));
  await walkScreen(page, "a field in a shape");
  await page.setContent(field("dimgray"));
  await expect(walkScreen(page, "a field in a box")).rejects.toThrow(/focus does not show/);
});
