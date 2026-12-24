// A gift to another account in one browser: to the payment provider, back
// later, and the payment's end. This suite's hub takes no payments, so the spec
// stands in for its answers about money and for the provider's page. The whole
// way against a hub that does is apps/admin/e2e/whole-payment.e2e.ts.

import { createHash } from "node:crypto";
import { expect, test } from "../fixtures";
import { findByHandle, openApp, secondAccount, signedInAccount } from "../support/app";
import { expectAccessible } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

const PROVIDER = "https://provider.example/pay";

test("a person gives money, closes the page, and learns later what became of it, while the browser keeps no more than the payment's id @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  const terms = { minimum: 200, maximum: 25_000, commission_basis_points: 1000, monthly: true };
  const sent: Record<string, unknown>[] = [];
  let state = "open";
  await page.route("**/payments/**", (route) => {
    const url = route.request().url();
    if (url.includes("/recipients/")) {
      return route.fulfill({ json: { can_receive: true, ...terms } });
    }
    if (url.includes("/supporters/")) return route.fulfill({ json: { accounts: [] } });
    if (route.request().method() === "POST") {
      sent.push(route.request().postDataJSON());
      return route.fulfill({ json: { url: PROVIDER, expires_at: 4_000_000_000 } });
    }
    const times = { opened_at: 1, expires_at: 4_000_000_000, paid_at: null };
    return route.fulfill({ json: { ...sent[0], state, monthly: null, ...times } });
  });
  const { profile } = await secondAccount(newContext);
  await signedInAccount(page);
  const back = new URL("/from-provider/support", page.url()).href;
  await page.route(PROVIDER, (route) =>
    route.fulfill({ contentType: "text/html", body: `<a href="${back}">Back</a>` }),
  );
  await findByHandle(page, profile.handle);
  // The hub's own text, as its bytes came.
  const legal = page.waitForResponse("**/legal/support/en");
  await page.getByRole("link", { name: text("money.support") }).click();
  const agreed = createHash("sha256")
    .update(await (await legal).body())
    .digest("hex");
  await page.getByTestId("amount").fill("10.50");
  await page.getByRole("checkbox", { name: text("money.adult") }).click();
  await shoot(page, "the form");
  await walkScreen(page, "the form");
  await expectAccessible(page, "the form");
  await page.getByRole("button", { name: text("money.toProvider") }).click();
  await page.waitForURL(PROVIDER);
  expect(sent[0]?.["terms"]).toBe(agreed);

  // The person closed that page, and comes back to the form's address.
  await openApp(page, `/support/${profile.handle}`);
  const kept = () => page.evaluate(() => localStorage.getItem("whitespace.payment"));
  expect(JSON.parse((await kept()) ?? "{}").value).toBe(sent[0]?.["id"]);
  await page.getByRole("button", { name: text("money.give.another") }).click();
  await expect(page.getByText(text("money.give.earlier"))).toBeVisible();
  await expect(page.getByRole("heading", { level: 1 }).locator("..")).toBeFocused();
  await openApp(page, "/from-provider/support");
  await page.getByRole("button", { name: text("money.payment.goOn") }).click();
  await page.waitForURL(PROVIDER);
  expect(sent[1]).toEqual(sent[0]);
  state = "paid";
  await page.getByRole("link", { name: "Back" }).click();
  await expect(page.getByTestId("payment-state")).toHaveText(text("money.payment.paid"));
  await shoot(page, "paid");
  expect(await kept()).toBeNull();
});
