// Three payments from one person to another, from the first page to the last
// cent, in the people's app and the staff app against one real hub. Only the
// payment provider is a double, whose own pages the browser visits:
// bins/ws-api/examples/test_hub/payments.rs. The test says when the hub hears
// from the provider and when days pass.
//
// It runs after setup.e2e.ts, by its name: a test there lists every member of
// the staff of the shared hub, and this one enrols another.

import type { BrowserContext, Page } from "@playwright/test";
import en from "../../../packages/i18n/messages/admin/en.json";
import {
  findByHandle,
  openApp,
  secondAccount,
  signedInAccount,
} from "../../mobile/e2e/support/app";
import { text } from "../../mobile/e2e/support/messages";
import { expect, test } from "./fixtures";
import { link, signInMember } from "./support";

const HOUR = 3600;
const DAY = 24 * HOUR;

test.use({ people: true, viewport: { width: 360, height: 780 } });

test("what a person gives reaches the other after seven days and their bank in time, or goes back through staff or the bank, and giver, recipient, staff and the provider agree at each step", async ({
  page: giver,
  admin,
  newContext,
  shoot,
}) => {
  const provider = async (path: string) => {
    const answer = await fetch(`${admin.stack.hubUrl}/test-provider/${path}`, { method: "POST" });
    if (!answer.ok) throw new Error(`${path}: ${await answer.text()}`);
    return answer.status === 204 ? null : answer.json();
  };
  /** The double's pages have no address on this machine, so the way there leads to the hub. */
  const leadToProvider = (context: BrowserContext) =>
    context.route(/^https:\/\/(checkout|connect)\.example\.com\//, (route) => {
      const { hostname, pathname } = new URL(route.request().url());
      const location = `${admin.stack.hubUrl}/test-provider/${hostname.split(".")[0]}${pathname}`;
      return route.fulfill({ status: 302, headers: { location } });
    });
  const press = (page: Page, name: string) =>
    page.getByRole("button", { name, exact: true }).click();
  /** What the two lists say of the newest payment, each read anew. */
  const newest = async () => {
    await Promise.all([openApp(giver, "/support-given"), openApp(recipient, "/support-received")]);
    return {
      given: giver.getByTestId("payment").first(),
      received: recipient.getByTestId("payment").first(),
    };
  };
  /** Two looks an hour apart, since the first allows for what is on its way. */
  const compare = async () => {
    await provider(`later/${HOUR}`);
    return provider(`later/${HOUR}`);
  };

  const { page: recipient, profile } = await secondAccount(newContext);
  const staff = await (await newContext()).newPage();
  await staff.setViewportSize({ width: 1280, height: 800 });
  await Promise.all([signedInAccount(giver), signInMember(staff, admin, ["finance"])]);
  await Promise.all([leadToProvider(giver.context()), leadToProvider(recipient.context())]);

  await test.step("set up receiving", async () => {
    await openApp(recipient, "/receive-money");
    await press(recipient, text("money.receive.chooseCountry"));
    await press(recipient, "Germany");
    await recipient.getByRole("checkbox", { name: text("money.adult") }).click();
    await recipient.getByRole("checkbox", { name: text("money.receive.notice") }).click();
    await press(recipient, text("money.toProvider"));
    await press(recipient, "Answer");
    const receiving = recipient.getByTestId("receiving");
    await expect(receiving).toHaveText(text("money.receive.pending"));
    await shoot(recipient, "back before the hub knows");
    await provider("events");
    await press(recipient, text("money.payment.check"));
    await expect(receiving).toHaveText(text("money.receive.enabled"));
  });

  /** Gives from the recipient's page, up to the page of the provider. */
  const give = async (amount: string, visibility: "recipient" | "unnamed") => {
    await openApp(giver);
    await findByHandle(giver, profile.handle);
    await giver.getByRole("link", { name: text("money.support") }).click();
    await giver.getByTestId("amount").fill(amount);
    await press(giver, text(`money.give.${visibility}`));
    await giver.getByRole("checkbox", { name: text("money.adult") }).click();
    await press(giver, text("money.toProvider"));
  };
  const state = giver.getByTestId("payment-state");
  const pay = async () => {
    await press(giver, "Pay");
    await expect(state).toContainText("This payment is not confirmed.");
    await provider("events");
    await press(giver, text("money.payment.check"));
    await expect(state).toHaveText(text("money.payment.paid"));
  };
  /** Opens the payment as staff by the number in the giver's receipt. */
  const lookUp = async () => {
    const { given } = await newest();
    await given.getByRole("button", { name: text("money.receipt.title") }).click();
    const number = await given.getByText(/^Number of the payment:/).textContent();
    const id = number?.match(/[0-9a-f]{32}/)?.[0] ?? "";
    await link(staff, en["payments.title"]).click();
    await staff.getByRole("textbox", { name: en["payments.id"] }).fill(id);
    await press(staff, en["payments.find_open"]);
    return id;
  };
  const now = staff.getByTestId("payment-now");
  const readAgain = () => press(staff, en["payments.read_one"]);

  await test.step("a payment that arrives", async () => {
    await give("10.50", "recipient");
    await press(giver, "Decline");
    await expect(giver.getByText("The card was declined.")).toBeVisible();
    await press(giver, "Cancel");
    await expect(state).toContainText("This payment is not confirmed.");
    await press(giver, text("money.payment.goOn"));
    await pay();

    // The hub writes it within a second or so, and the page reads when it opens.
    await expect(async () => {
      await openApp(recipient, "/inbox");
      const notification = recipient.getByText(text("notifications.supportReceived"));
      await expect(notification).toBeVisible({ timeout: 1_000 });
    }).toPass();
    await recipient.getByRole("link", { name: text("money.received.title") }).click();
    await lookUp();
    await shoot(giver, "the receipt");
    await expect(giver.getByText("Whitespace kept a commission of €1.05")).toBeVisible();
    let { given, received } = await newest();
    await expect(given).toContainText(text("money.payment.paid"));
    await expect(received).toContainText("€10.50");
    await expect(received).toContainText("Robin Example");
    await expect(received).toContainText("Your share: €9.05.");
    const paidOn = (await received.getByRole("heading").textContent())?.split(" on ")[1];
    const due = new Date(Date.parse(`${paidOn} UTC`) + 7 * DAY * 1000);
    await expect(received).toContainText(text("money.received.arriving", { date: due }));
    await expect(now).toContainText("€10.50");
    await expect(now).toContainText(en["payments.supporter.paid"]);
    await expect(now).toContainText(en["payments.transfer.scheduled"]);

    expect(await provider(`later/${6 * DAY}`)).toEqual({ balances: [0], faults: [] });
    expect(await provider(`later/${DAY}`)).toEqual({ balances: [905], faults: [] });
    ({ given, received } = await newest());
    await expect(given).toContainText(text("money.payment.paid"));
    await expect(received).toContainText(text("money.received.transferred"));
    await readAgain();
    await expect(now).toContainText(en["payments.transfer.confirmed"]);
    expect(await compare()).toEqual({ balances: [905], faults: [] });
  });

  await test.step("a payment that staff give back", async () => {
    await give("20", "unnamed");
    await pay();
    await lookUp();
    await expect(now).toContainText("€20.00");
    await press(staff, en["payments.do.refund"]);
    await staff.getByRole("textbox", { name: en["payments.reason"] }).fill("A stolen card.");
    await press(staff, en["payments.submit"]);
    await staff.getByRole("button", { name: en["payments.do.refund"] }).last().click();
    await expect(staff.getByTestId("payment-note")).toHaveText(en["payments.done"]);
    let { given, received } = await newest();
    await expect(given).toContainText(text("money.payment.goingBack"));
    await expect(received).toContainText(text("money.received.unnamed"));
    await expect(received).toContainText(text("money.received.going_back"));
    await expect(now).toContainText(en["payments.transfer.held"]);

    expect(await compare()).toEqual({ balances: [905], faults: [] });
    ({ given, received } = await newest());
    await expect(given).toContainText(text("money.payment.given_back"));
    await expect(given).toContainText(text("money.gone_back.operator"));
    await expect(received).toContainText(text("money.received.given_back"));
    // It would tell who gave it: only somebody with a name is told why.
    await expect(received).not.toContainText(text("money.gone_back.operator"));
    await readAgain();
    await expect(now).toContainText(en["payments.supporter.given_back"]);
    await expect(now).toContainText(en["payments.transfer.cancelled"]);
    await shoot(staff, "refunded");
  });

  await test.step("a payment that the bank takes back after it arrived", async () => {
    await give("10", "recipient");
    await pay();
    const id = await lookUp();
    expect(await provider(`later/${7 * DAY}`)).toEqual({ balances: [905 + 860], faults: [] });
    await provider(`disputes/${id}/open`);
    await provider("events");
    let { given, received } = await newest();
    await expect(given).toContainText(text("money.payment.disputed"));
    await expect(received).toContainText("Your share: €8.60.");
    await expect(received).toContainText(text("money.received.disputed"));
    await readAgain();
    await expect(now).toContainText(en["payments.supporter.disputed"]);
    await shoot(giver, "disputed");
    await shoot(recipient, "disputed");
    await shoot(staff, "disputed");

    await provider(`disputes/${id}/lost`);
    await provider("events");
    expect(await compare()).toEqual({ balances: [905], faults: [] });
    ({ given, received } = await newest());
    for (const words of [given, received]) {
      await expect(words).toContainText(text("money.gone_back.bank"));
    }
    await expect(given).toContainText(text("money.payment.given_back"));
    await expect(received).toContainText(text("money.received.given_back"));
    await expect(received).not.toContainText("Your share");
    await readAgain();
    await expect(now).toContainText(en["payments.supporter.given_back"]);
    await staff.getByRole("link", { name: en["payments.back"] }).click();
    await press(staff, en["payments.read"]);
    await expect(staff.getByTestId("payments-empty")).toBeVisible();
  });

  await test.step("a payout to the bank before the provider's time is up", async () => {
    const payouts = recipient.getByTestId("payouts");
    await openApp(recipient, "/receive-money");
    await expect(payouts).toContainText(text("money.payouts.sum", { enough: "€25.00" }));
    await shoot(recipient, "waits for more");
    expect(await provider(`later/${59 * DAY}`)).toEqual({ balances: [905], faults: [] });
    expect(await provider(`later/${2 * DAY}`)).toEqual({ balances: [0], faults: [] });
    await openApp(recipient, "/receive-money");
    await expect(payouts).toContainText(text("money.payouts.none"));
    await expect(payouts).toContainText("€9.05");
    await expect(payouts).toContainText(text("money.payouts.in_transit"));
    await shoot(recipient, "paid out");
    expect(await compare()).toEqual({ balances: [0], faults: [] });
  });
});
