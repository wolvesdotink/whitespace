import { expect, test } from "../fixtures";
import {
  appReady,
  expectWelcome,
  hubSignOut,
  openAccount,
  openApp,
  openProfile,
  signedInAccount,
  signOutConfirm,
} from "../support/app";
import { text } from "../support/messages";
import { stored } from "../support/storage";

test("signing out on the account screen leaves nothing of the account in the browser", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openProfile(page);
  await openAccount(page);
  await expect(
    page.getByRole("heading", { name: text("account.title"), exact: true }),
  ).toBeVisible();
  await shoot(page, "account");
  await page.getByRole("button", { name: text("account.signOut") }).click();
  await expect(page.getByTestId("confirm-question")).toContainText(text("account.confirm"));
  await shoot(page, "account confirm");
  const atHub = hubSignOut(page);
  await signOutConfirm(page).click();
  const signedOut = await atHub;
  expect(signedOut.status, "a first sign-out of the key").toBe(201);
  expect(signedOut.receipt).toMatchObject({ kind: "sign_out" });
  await expect(page.getByText(text("welcome.signedOut"))).toBeVisible({ timeout: 20_000 });
  await shoot(page, "signed out");

  // The person has the words, so this browser holds nothing to come back with.
  expect((await stored(page)).keys).not.toContain("whitespace/secrets/account");

  await page.reload();
  await appReady(page);
  await expectWelcome(page);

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

test("a window too low for a screen and its actions scrolls both as one page, and keeps a question in sight", async ({
  page,
  shoot,
}) => {
  const { width, height } = page.viewportSize() ?? { width: 390, height: 844 };
  const low = { width, height: 300 };
  await page.setViewportSize(low);
  await openApp(page);
  await expect(page.getByRole("heading", { name: text("welcome.title") })).toBeInViewport({
    ratio: 1,
  });
  await shoot(page, "welcome in a low window");
  const privacy = page.getByRole("link", { name: text("legal.privacy"), exact: true });
  const create = page.getByRole("button", { name: text("welcome.create") });
  await page.mouse.move(width / 2, low.height / 2);
  for (const part of [privacy, create]) {
    await expect(part).not.toBeInViewport();
    await expect(async () => {
      await page.mouse.wheel(0, 100);
      await expect(part).toBeInViewport({ ratio: 1, timeout: 250 });
    }).toPass();
  }
  await shoot(page, "end of welcome in a low window");

  await page.setViewportSize({ width, height });
  await signedInAccount(page);
  await openProfile(page);
  await openAccount(page);
  await page.setViewportSize(low);
  await page.getByRole("button", { name: text("account.signOut") }).click();
  await expect(signOutConfirm(page)).toBeInViewport({ ratio: 1 });
  await shoot(page, "question in a low window");
});
