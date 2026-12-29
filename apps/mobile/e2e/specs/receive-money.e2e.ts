// The way to the payment provider and back in one browser tab. This suite's
// hub takes no payments, so the spec stands in for its answers about money and
// for the provider's page.

import { expect, test } from "../fixtures";
import { openAccount, openApp, openProfile, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

const PROVIDER = "https://provider.example/setup";

test("a person goes to the payment provider's page and comes back signed in, to what the hub then says", async ({
  page,
  shoot,
}) => {
  let state: string | null = null;
  await page.route("**/payments/onboarding", async (route) => {
    if (route.request().method() === "GET")
      return route.fulfill({ json: { state, countries: ["DE"] } });
    expect(route.request().postDataJSON()).toEqual({
      adult: true,
      legal_notice_read: true,
      words: 1,
      country: "DE",
    });
    state = "pending";
    return route.fulfill({ json: { url: PROVIDER } });
  });
  await signedInAccount(page);
  const back = new URL("/from-provider/receiving", page.url()).href;
  await page.route(PROVIDER, (route) =>
    route.fulfill({ contentType: "text/html", body: `<a href="${back}">Back</a>` }),
  );
  await openProfile(page);
  await openAccount(page);
  await page.getByRole("link", { name: text("money.receive.title") }).click();
  const receiving = page.getByTestId("receiving");
  await expect(receiving).toHaveText(text("money.receive.not_begun"));
  await page.getByRole("button", { name: text("money.receive.chooseCountry") }).click();
  await shoot(page, "the countries");
  await page.getByRole("button", { name: "Germany" }).click();
  await page.getByRole("checkbox", { name: text("money.adult") }).click();
  await page.getByRole("checkbox", { name: text("money.receive.notice") }).click();
  await expectNoHorizontalOverflow(page, "the statement");
  await shoot(page, "the statement");
  await walkScreen(page, "the statement");
  await expectAccessible(page, "the statement");

  await page.getByRole("button", { name: text("money.toProvider") }).click();
  await page.waitForURL(PROVIDER);
  state = "in_review";
  await page.getByRole("link", { name: "Back" }).click();
  await expect(receiving).toHaveText(text("money.receive.in_review"));
  await shoot(page, "back from the provider");

  state = "enabled";
  // Late enough to be still to come on any day this runs.
  const bank = { since: 4_101_235_200, opens_at: 4_102_444_800 };
  const next = { wait: "new_bank", at: bank.opens_at };
  await page.route("**/payments/payouts", (route) =>
    route.fulfill({ json: { next, enough: 2500, bank, payouts: [] } }),
  );
  await openApp(page, "/receive-money");
  await expect(page.getByTestId("new-bank")).toBeVisible();
  await expectNoHorizontalOverflow(page, "a new bank account");
  await shoot(page, "a new bank account");
  await walkScreen(page, "a new bank account");
  await expectAccessible(page, "a new bank account");
});
