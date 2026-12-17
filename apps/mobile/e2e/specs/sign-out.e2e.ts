import { expect, test } from "../fixtures";
import { appReady, hubSignOut, openAccount, openProfile, signedInAccount } from "../support/app";
import { text } from "../support/messages";
import { stored } from "../support/storage";

test("signing out on the account screen ends on the signed-out screen, also after a reload @desktop", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openProfile(page);
  await openAccount(page);
  await expect(page.getByRole("heading", { name: text("account.title") })).toBeVisible();
  await shoot(page, "account");
  await page.getByRole("button", { name: text("account.signOut") }).click();
  await expect(page.getByTestId("confirm-question")).toContainText(text("account.confirm"));
  await shoot(page, "account confirm");
  const atHub = hubSignOut(page);
  await page
    .getByTestId("confirm")
    .getByRole("button", { name: text("account.signOut") })
    .click();
  const signedOut = await atHub;
  expect(signedOut.status, "a first sign-out of the key").toBe(201);
  expect(signedOut.receipt).toMatchObject({ kind: "sign_out" });
  await expect(page.getByTestId("signed-out")).toBeVisible({ timeout: 20_000 });
  await expect(page.getByRole("heading", { name: text("signedOut.title") })).toBeVisible();
  await expect(page.getByText(text("signedOut.body"))).toBeVisible();
  await shoot(page, "signed out");

  // The root key stays in this browser, as the identity protocol asks.
  expect((await stored(page)).keys).toContain("whitespace/secrets/account");

  await page.reload();
  await appReady(page);
  await expect(page.getByTestId("signed-out")).toBeVisible();
  await expect(page.getByRole("button", { name: text("signedOut.remove") })).toBeVisible();

  // The hub keeps the key revoked: the same statement again gets 200 with
  // the first revocation's receipt, as the API document says for a key
  // revoked before.
  const again = await page.request.post(signedOut.url, {
    data: signedOut.body,
    headers: { "Content-Type": "application/json" },
  });
  expect(again.status(), "a sign-out of a key revoked before").toBe(200);
  const receipt: unknown = await again.json();
  expect(receipt).toEqual(signedOut.receipt);
});
