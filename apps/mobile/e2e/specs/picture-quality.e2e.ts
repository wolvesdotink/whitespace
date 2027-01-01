// How good photos and videos look on this device. What a player makes of it is
// in recordings.e2e.ts and in the tests of packages/crypto.

import { expect, test } from "../fixtures";
import { openAccount, openProfile, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test("the quality of photos and videos is a choice that stays on the device and that the hub never hears", async ({
  page,
  shoot,
}) => {
  await signedInAccount(page);
  await openProfile(page);
  await openAccount(page);
  await page.getByRole("link", { name: text("quality.title") }).click();
  const choice = (id: Parameters<typeof text>[0]) =>
    page.getByRole("button", { name: text(id), exact: true });
  await expect(choice("quality.automatic")).toHaveAttribute("aria-pressed", "true");
  await shoot(page, "quality");
  await expectNoHorizontalOverflow(page, "the quality of photos and videos");
  await expectAccessible(page, "the quality of photos and videos");
  await walkScreen(page, "the quality of photos and videos");

  const sent: string[] = [];
  page.on("request", (request) => {
    sent.push(`${request.url()} ${request.postData() ?? ""}`);
  });
  await choice("quality.sparing").click();
  await expect(page.getByTestId("quality-means")).toHaveText(text("quality.sparingMeans"));
  await page.reload();
  await expect(choice("quality.sparing")).toHaveAttribute("aria-pressed", "true");
  expect(sent.filter((one) => /sparing/.test(one))).toEqual([]);
});
