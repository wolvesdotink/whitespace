// The page behind the link of a mail about a way back. The spec answers in
// the hub's place: the test hub keeps no email addresses.

import { expect, test } from "../fixtures";
import { openApp } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

const [FIRST, SECOND] = ["Rmlyc3QtdG9rZW4", "U2Vjb25kLXRva2Vu"];
const RUNS = {
  account: "ab".repeat(16),
  recovery: { started_at: 1_900_000_000, opens_at: 9_000_000_000, ends_at: 9_002_592_000 },
};

test("somebody without a device stops a way back by the link in the mail", async ({
  page,
  requests,
  shoot,
}) => {
  // As in a browser that has none or turned it off. The guard reports what the page throws.
  await page.addInitScript(() => Reflect.deleteProperty(globalThis, "WebAssembly"));
  const posted: string[] = [];
  await page.route("**/identity/recovery-links", (route) => {
    posted.push(`read ${route.request().postData()}`);
    return route.fulfill({ json: RUNS });
  });
  await page.route("**/identity/recovery-links/stop", (route) => {
    posted.push(`stop ${route.request().postData()}`);
    return route.fulfill({ status: 204 });
  });
  const press = page.getByRole("button", { name: text("stop.press") });

  // A mail program or a person can add the slash.
  await openApp(page, `/stop/#${FIRST}`);
  await expect(press).toBeVisible();
  await expect(page).toHaveURL("/stop");
  await expect(page).toHaveTitle(text("stop.title"));
  await expectNoHorizontalOverflow(page, "stop");
  await shoot(page, "stop");
  await walkScreen(page, "stop");
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `stop (${scheme})`);
  }

  // A second link in the same tab changes only what is behind the `#`.
  await page.evaluate((token) => location.assign(`/stop#${token}`), SECOND);
  await expect.poll(() => posted.length).toBe(2);
  await expect(page).toHaveURL("/stop");
  await press.click();
  await expect(page.getByText(text("stop.stopped"))).toBeVisible();
  const body = (token: string) => JSON.stringify({ token });
  expect(posted).toEqual([`read ${body(FIRST)}`, `read ${body(SECOND)}`, `stop ${body(SECOND)}`]);

  await page.goBack();
  await expect(page).toHaveURL("/stop");
  await page.reload();
  await expect(page.getByText(text("stop.noLink"))).toBeVisible();
  const kept = await page.evaluate(() =>
    JSON.stringify([{ ...localStorage }, { ...sessionStorage }]),
  );
  for (const token of [FIRST, SECOND]) {
    expect(kept).not.toContain(token);
    expect(requests.filter((url) => url.includes(token))).toEqual([]);
  }
});
