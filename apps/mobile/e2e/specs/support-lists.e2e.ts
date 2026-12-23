// What an account got and gave. No hub has a payment provider yet, so the
// spec stands in for the hub's answers about money. The legal notice in the
// receipt is the hub's own.

import { readFile } from "node:fs/promises";
import { expect, test } from "../fixtures";
import { openAccount, openApp, openProfile, secondAccount, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

const NOON = 1_800_014_400;

test("a person reads what they got, and keeps a receipt of what they gave @desktop", async ({
  page,
  newContext,
  stack,
  shoot,
}) => {
  const { profile } = await secondAccount(newContext);
  const other = await hubAccountOf(stack.hubUrl, profile.handle);
  const both = { visibility: "recipient", amount: 1000, commission: 100, paid_at: NOON };
  const got = { ...both, fee: 50, share: 850, due_at: NOON + 7 * 86_400, giver: other };
  const gave = { ...both, recipient: other, terms: "", opened_at: NOON, expires_at: NOON };
  await page.route("**/payments/onboarding", (route) =>
    route.fulfill({ json: { state: "enabled", countries: ["DE"] } }),
  );
  await page.route("**/payments/received", (route) =>
    route.fulfill({
      json: {
        payments: [
          { ...got, id: "3".repeat(32), state: "arriving" },
          { ...got, id: "2".repeat(32), state: "held", giver: null, visibility: "unnamed" },
          { ...got, id: "1".repeat(32), state: "given_back", share: 0, gone_back: "bank" },
        ],
      },
    }),
  );
  await page.route("**/payments/support", (route) =>
    route.fulfill({
      json: {
        payments: [
          { ...gave, id: "5".repeat(32), state: "paid" },
          { ...gave, id: "4".repeat(32), state: "given_back", gone_back: "operator" },
        ],
      },
    }),
  );
  await signedInAccount(page);
  await openProfile(page);
  await openAccount(page);
  await page.getByRole("link", { name: text("money.received.title") }).click();
  const payments = page.getByTestId("payment");
  await expect(payments).toHaveCount(3);
  await expect(payments.first()).toContainText(profile.name);
  await shoot(page, "received");
  await expectNoHorizontalOverflow(page, "received");
  await walkScreen(page, "received");
  await expectAccessible(page, "received");

  await openApp(page, "/account");
  await page.getByRole("link", { name: text("money.given.title") }).click();
  await payments
    .first()
    .getByRole("button", { name: text("money.receipt.title") })
    .click();
  const save = page.getByRole("button", { name: text("money.receipt.save") });
  await save.scrollIntoViewIfNeeded();
  await shoot(page, "the receipt");
  await expectNoHorizontalOverflow(page, "the receipt");
  await walkScreen(page, "the receipt");
  await expectAccessible(page, "the receipt");
  const download = page.waitForEvent("download");
  await save.click();
  const saved = await readFile(await (await download).path(), "utf8");
  expect(saved).toContain(text("money.receipt.noInvoice"));
  expect(saved).toContain("Musterstraße 1");
});
