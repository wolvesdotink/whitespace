// Support that a person gives each month, in the people's app against a real
// hub: how it begins, a second month, one that fails, new terms and the stop.
// The payment provider is a double, as in whole-payment.e2e.ts. The app is
// 195 wide, as a phone is whose text is twice as large.

import {
  findByHandle,
  openApp,
  secondAccount,
  signedInAccount,
} from "../../mobile/e2e/support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../../mobile/e2e/support/checks";
import { walkScreen } from "../../mobile/e2e/support/keyboard";
import { text } from "../../mobile/e2e/support/messages";
import { answerProvider, leadToProvider, providerOf } from "../../mobile/e2e/support/provider";
import { expect, test } from "./fixtures";
import { press } from "./support";

const HOUR = 3600;
const DAY = 24 * HOUR;
const MONTH = 30 * DAY;

test.use({ people: true, viewport: { width: 360, height: 780 } });

test("a person gives every month, sees a month arrive and one fail, agrees to new terms and stops", async ({
  page: giver,
  admin,
  newContext,
  shoot,
}) => {
  const provider = providerOf(admin.stack);
  const { page: recipient, profile } = await secondAccount(newContext);
  await signedInAccount(giver);
  await Promise.all([leadToProvider(admin.stack, giver), leadToProvider(admin.stack, recipient)]);
  await answerProvider(recipient);
  await provider("events");
  await giver.setViewportSize({ width: 195, height: 844 });

  const support = giver.getByTestId("monthly-support");
  const state = giver.getByTestId("monthly-state");
  const look = async (name: string) => {
    await shoot(giver, name);
    await expectNoHorizontalOverflow(giver, name);
    await walkScreen(giver, name);
    await expectAccessible(giver, name);
  };
  /** The hub looks a day before the charge, when it asks for the month, and on the day. */
  const untilDue = async () => {
    await provider(`later/${MONTH - DAY}`);
    await provider(`later/${DAY}`);
  };
  /** The provider charges the month that is due, or fails to, and the hub hears of it. */
  const month = async (end: "paid" | "failed") => {
    await provider(`months/${id}/${end}`);
    await provider("events");
    await provider(`later/${HOUR}`);
    await openApp(giver, "/support-monthly");
  };

  await findByHandle(giver, profile.handle);
  await giver.getByRole("link", { name: text("money.support") }).click();
  await giver.getByTestId("amount").fill("10");
  await press(giver, text("money.give.monthly"));
  await expect(giver.getByTestId("monthly-means")).toContainText("and €10.00 again every month");
  await giver.getByRole("checkbox", { name: text("money.adult") }).click();
  await look("the form");
  const asked = giver.waitForRequest("**/payments/support");
  await press(giver, text("money.toProvider"));
  const { id } = (await asked).postDataJSON();
  await press(giver, "Pay");
  await expect(giver.getByTestId("payment-state")).toContainText("This payment is not confirmed.");
  await provider("events");
  await provider(`later/${HOUR}`);
  await press(giver, text("money.payment.check"));
  await giver.getByRole("link", { name: text("money.monthly.title") }).click();
  await expect(support).toContainText(profile.name);
  await expect(state).toContainText("The next payment comes on");
  const first = await state.textContent();
  await look("begun");

  await untilDue();
  await month("paid");
  await expect(state).not.toHaveText(first ?? "");
  await openApp(giver, "/support-given");
  await expect(giver.getByTestId("payment")).toHaveCount(2);

  await untilDue();
  await month("failed");
  await expect(state).toHaveText(text("money.monthly.charge_failed"));
  await look("a month failed");
  await month("paid");
  await expect(state).toContainText("The next payment comes on");

  await provider("new-terms");
  await provider(`later/${DAY}`);
  // The hub writes it within a second or so, and the page reads when it opens.
  await expect(async () => {
    await openApp(giver, "/inbox");
    const told = giver.getByText(text("notifications.monthlyTermsChanged"));
    await expect(told).toBeVisible({ timeout: 1_000 });
  }).toPass();
  const way = giver.getByRole("link", { name: text("money.monthly.title") });
  await way.first().click();
  await press(giver, text("money.monthly.readAgreed"));
  await expect(support).toContainText("Applies from 1 January 2026");
  await press(giver, text("money.monthly.readTerms"));
  await expect(support).toContainText("Applies from 1 January 2027");
  await look("new terms");
  await press(giver, text("money.monthly.agree"));
  await expect(support).not.toContainText(text("money.monthly.terms"));
  await expect(state).toBeFocused();

  await giver.getByRole("button", { name: /^Stop €10\.00 each month for/ }).click();
  await look("the question");
  await press(giver, text("money.monthly.stop"));
  await expect(state).toContainText("You stopped this support on");
  await expect(state).toContainText("The last payment reached Whitespace on");
  await expect(state).toBeFocused();
  await look("stopped");
  await expect(provider(`months/${id}/paid`)).rejects.toThrow("the subscription has ended");
});
