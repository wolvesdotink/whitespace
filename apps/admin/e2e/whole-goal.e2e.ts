// A goal in the people's app against a real hub: somebody sets it, somebody
// else gives towards it, and a stranger sees the bar once time has passed.
// The payment provider is a double, as in whole-payment.e2e.ts. The app is
// 195 wide, as a phone is whose text is twice as large.

import { openApp, secondAccount, signedInAccount } from "../../mobile/e2e/support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../../mobile/e2e/support/checks";
import { walkScreen } from "../../mobile/e2e/support/keyboard";
import { text } from "../../mobile/e2e/support/messages";
import { answerProvider, leadToProvider, providerOf } from "../../mobile/e2e/support/provider";
import { expect, test } from "./fixtures";
import { press } from "./support";

const DAY = 24 * 3600;

test.use({ people: true, viewport: { width: 360, height: 780 } });

test("a person sets a goal, somebody gives towards it, and a stranger sees the bar", async ({
  page: giver,
  admin,
  newContext,
  shoot,
}) => {
  const provider = providerOf(admin.stack);
  const { page: recipient, profile } = await secondAccount(newContext);
  await signedInAccount(giver);
  const stranger = await (await newContext()).newPage();
  await Promise.all([leadToProvider(admin.stack, giver), leadToProvider(admin.stack, recipient)]);
  await answerProvider(recipient);
  await provider("events");
  for (const page of [giver, recipient, stranger]) {
    await page.setViewportSize({ width: 195, height: 844 });
  }
  const look = async (page: typeof giver, name: string) => {
    await shoot(page, name);
    await expectNoHorizontalOverflow(page, name);
    await walkScreen(page, name);
    await expectAccessible(page, name);
  };
  const raised = stranger.getByTestId("raised");
  const visit = () => openApp(stranger, `/u/${profile.handle}`);

  await openApp(recipient, "/receive-money");
  await press(recipient, text("money.goal.set"));
  await recipient.getByTestId("goal-amount").fill("100");
  await recipient.getByTestId("goal-words").fill("A new saddle.");
  await expect(recipient.getByText(text("money.goal.means", { of: "person" }))).toBeVisible();
  await look(recipient, "the form");
  await press(recipient, text("money.goal.save"));
  const goal = recipient.getByTestId("goal");
  await expect(goal).toContainText("People have paid €0.00 of €100.00.");
  await expect(goal.getByRole("heading").locator("..")).toBeFocused();
  const total = recipient.getByTestId("total");
  await total.getByRole("button", { name: text("money.yes"), exact: true }).click();
  await expect(recipient.getByTestId("raised")).toContainText("Less than 10 euros");
  await look(recipient, "a goal");

  await openApp(giver, `/support/${profile.handle}`);
  await giver.getByTestId("amount").fill("42");
  await expect(giver.getByTestId("towards")).toContainText("A new saddle.");
  await giver.getByRole("checkbox", { name: text("money.adult") }).click();
  await look(giver, "support for a goal");
  await press(giver, text("money.toProvider"));
  await press(giver, "Pay");
  await provider("events");
  await visit();
  await expect(raised).toContainText("Less than 10 percent of €100.00 so far");

  // It arrives a week later, and others see it from the next midnight on.
  await provider(`later/${7 * DAY}`);
  await provider(`later/${DAY}`);
  await visit();
  await expect(raised).toContainText("About 40 percent of €100.00");
  await expect(raised).toContainText("At least €20.00 of support in all");
  await look(stranger, "the bar");
  await openApp(recipient, "/support-received");
  await expect(recipient.getByTestId("payment")).toContainText("For the goal");
  await openApp(recipient, "/receive-money");
  await expect(goal).toContainText("People have paid €42.00 of €100.00.");
  await press(recipient, text("money.goal.end"));
  await press(recipient, text("money.goal.end"));
  await expect(goal).toContainText(text("money.goal.none", { of: "person" }));
  await visit();
  await expect(raised).toContainText("At least €20.00");
  await expect(raised).not.toContainText("A new saddle.");
});
