// The way to the payment provider and back in one browser tab. This suite's
// hub takes no payments, so the spec stands in for its answers about money and
// for the provider's page.

import { expect, test } from "../fixtures";
import { openAccount, openProfile, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

const PROVIDER = "https://provider.example/setup";

test("a person goes to the payment provider's page and comes back signed in, to what the hub then says @desktop", async ({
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
});
