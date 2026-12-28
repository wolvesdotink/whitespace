// A partnership to the end of its last month, in the people's app and the staff
// app against one real hub and the double of the payment provider. The terms
// name a last day on which a month begins, so the hub asks for a second month
// and for no third. The organisation confirms the first, and its money reaches
// the bank of whoever wrote for it. To the second it objects, and staff send the
// money out all the same: whole-part.e2e.ts walks the other decision.
//
// How both sides write such terms, and what others see of a partnership, is in
// apps/mobile/e2e/specs/partnership.e2e.ts.

import type { Page } from "@playwright/test";
import en from "../../../packages/i18n/messages/admin/en.json";
import {
  newProfile,
  openApp,
  openComposer,
  ownPost,
  postButton,
  secondAccount,
  signedInAccount,
} from "../../mobile/e2e/support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../../mobile/e2e/support/checks";
import { acceptedRequest, agreedTerms, answered } from "../../mobile/e2e/support/collaboration";
import { walkScreen } from "../../mobile/e2e/support/keyboard";
import { text } from "../../mobile/e2e/support/messages";
import { answerProvider, providerOf } from "../../mobile/e2e/support/provider";
import { expect, test } from "./fixtures";
import { link, press, signInMember } from "./support";

const HOUR = 3600;
const DAY = 24 * HOUR;
/** What the double counts as a month. */
const MONTH = 30 * DAY;

test.use({ people: true, viewport: { width: 360, height: 780 } });

const MUSEUM = "Harbour Museum";
const POSTS = ["The ferry comes at half past two.", "The crane is painted red."] as const;
const OBJECTION = "The post does not name the museum.";
const ANSWER = "The label below it does.";
const REASON = "The terms ask for a post with the label, and that is there.";

const confirm = (page: Page, name: string) =>
  page.getByTestId("confirm").getByRole("button", { name, exact: true }).click();
const follow = (page: Page, name: string) => page.getByRole("link", { name, exact: true }).click();
const state = (page: Page) => page.getByTestId("partnership-state");
/** The paid month at `at`, the newest first. */
const month = (page: Page, at: number) => page.getByTestId("partnership-month").nth(at);
const counts = (count: number) =>
  text("collaborations.partnership.published", { count, over: "no" });

async function inspect(page: Page, name: string): Promise<void> {
  await expectNoHorizontalOverflow(page, name);
  await walkScreen(page, name);
  await expectAccessible(page, name);
}

test("an organisation pays for two months: it confirms the first, whose money is paid out, objects to the second, which staff pay out too, and no third is charged", async ({
  page: vera,
  admin,
  newContext,
}) => {
  const { stack } = admin;
  const provider = providerOf(stack);
  const staff = await (await newContext()).newPage();
  await staff.setViewportSize({ width: 1280, height: 800 });
  const [{ page: ada }] = await Promise.all([
    secondAccount(newContext, newProfile("Ada Author")),
    signedInAccount(vera, newProfile("Vera Viewer")),
    signInMember(staff, admin, ["finance"]),
  ]);
  const accepted = await acceptedRequest(
    stack,
    { owner: vera, person: ada },
    { name: MUSEUM, title: "Posts from the harbour" },
  );
  const { organisation, request, person } = accepted;
  /** Lets time pass. Answers what Ada has at the provider, and what the comparison found. */
  const later = async (seconds: number) => {
    const { balances, faults } = await provider(`later/${seconds}`);
    return { balance: balances[person.account], faults };
  };
  await answerProvider(vera, organisation);
  await expect(vera.getByTestId("receiving")).toBeVisible();
  await provider("events");
  // A second month begins before this day, by the clock of the money, and a third after it.
  const lastStart = Math.floor((await provider("later/0")).now / DAY) + 45;
  await agreedTerms(accepted, {
    ...{ title: "Posts from the harbour", agreed: "", note: "" },
    ...{ answer_days: 0, change_rounds: 0, public_days: 30, shares_figures: false },
    ...({ owner: "second", payer: "second" } as const),
    monthly: { fee: 25_000, last_start: lastStart },
    parts: [{ kind: "post", by: "first", last_day: 0, shows: "A post from the harbour." }],
  });

  const parts = `/request-parts/${request}`;
  const own = `${parts}?organisation=${organisation}`;
  /** Both pages of the partnership, read anew. */
  const read = () => Promise.all([openApp(vera, own), openApp(ada, parts)]);
  const publish = async (post: string) => {
    await openApp(ada);
    await openComposer(ada);
    await ada.getByTestId("compose-text").fill(post);
    await press(ada, text("collaborations.partnership.change"));
    await press(ada, MUSEUM);
    await postButton(ada).click();
    await expect(ownPost(ada, post)).toBeVisible({ timeout: 20_000 });
  };
  /** €250.00 less the commission of €25.00 and the fee of €4.00 is on its way to the bank `times` times, and nothing is left behind. */
  const paidOut = async (times: number) => {
    expect(await later(HOUR)).toEqual({ balance: 0, faults: [] });
    await openApp(ada, "/receive-money");
    const payouts = ada.getByTestId("payouts");
    await expect(payouts.getByText(/€221\.00/)).toHaveCount(times);
  };

  await test.step("the first month, paid, with a post", async () => {
    await openApp(vera, own);
    await press(vera, text("collaborations.partnership.pay", { amount: "€250.00" }));
    await confirm(vera, text("collaborations.money.goOn"));
    await press(vera, "Pay");
    await expect(vera.getByText(text("collaborations.money.justPaid"))).toBeVisible();
    await provider("events");
    await press(vera, text("money.payment.check"));
    await expect(state(vera)).toHaveText(text("collaborations.partnership.running"));
    await publish(POSTS[0]);
  });

  await test.step("its end, before the next one is charged", async () => {
    // The hub asks for the next month in the last three days.
    await later(MONTH - DAY);
    await later(DAY);
    await read();
    for (const page of [vera, ada]) {
      await expect(state(page)).toContainText(text("collaborations.partnership.between"));
      await expect(month(page, 0)).toContainText(counts(1));
      await expect(month(page, 0)).toContainText("Whitespace holds the money until");
    }
    await inspect(vera, "a month that is over, to the side that pays");
  });

  const { payments } = await answered(person.client.get("/payments/parts", {}));
  const nextMonth = () => provider(`months/${payments[0]?.id}/paid`);
  await test.step("the second month, charged by itself", async () => {
    await nextMonth();
    await provider("events");
    await later(HOUR);
    await read();
    await expect(month(vera, 0)).toContainText(counts(0));
    await expect(month(vera, 1)).toContainText(counts(1));
    await expect(state(vera)).toHaveText(text("collaborations.partnership.running"));
  });

  await test.step("the first month, confirmed and paid out", async () => {
    await press(vera, text("collaborations.partnership.confirm"));
    await inspect(vera, "the question before a month is confirmed");
    await confirm(vera, text("collaborations.partnership.confirm"));
    await expect(month(vera, 1)).toContainText("The money for this month goes to");
    await openApp(ada, parts);
    await expect(month(ada, 1)).toContainText(
      text("collaborations.partnership.monthReleased", { by: "you", who: "" }),
    );
    await paidOut(1);
  });

  await test.step("the second month, to its end, and no third", async () => {
    await publish(POSTS[1]);
    await later(MONTH - DAY);
    await openApp(ada, parts);
    await expect(state(ada)).toContainText(text("collaborations.partnership.ending"));
    await later(DAY);
    await expect(nextMonth()).rejects.toThrow("the subscription has ended");
    await read();
    for (const page of [vera, ada]) {
      // The hub's own clock stays before the last day, so an owner could begin anew.
      await expect(state(page)).toContainText(
        text("collaborations.partnership.over", { payable: "yes" }),
      );
      await expect(page.getByTestId("partnership-month")).toHaveCount(2);
    }
  });

  await test.step("an objection to it, its answer and the decision", async () => {
    await follow(vera, text("collaborations.objection.object", { of: "month" }));
    await vera.getByTestId("objection-text").fill(OBJECTION);
    await inspect(vera, "the form for an objection to a month");
    await press(vera, text("collaborations.objection.send"));
    await confirm(vera, text("collaborations.objection.send"));
    await expect(month(vera, 0)).toContainText(OBJECTION);

    await openApp(ada, parts);
    await follow(ada, text("collaborations.objection.answer"));
    await ada.getByTestId("objection-text").fill(ANSWER);
    await press(ada, text("collaborations.objection.sendAnswer"));
    await confirm(ada, text("collaborations.objection.sendAnswer"));
    await expect(month(ada, 0)).toContainText(ANSWER);

    await link(staff, en["payments.title"]).click();
    await staff.getByTestId("objections").getByRole("link").click();
    const said = staff.getByTestId("objection-said");
    await expect(said).toContainText(OBJECTION);
    await expect(said).toContainText(ANSWER);
    await expect(staff.getByTestId("objection-agreed")).toContainText("€250.00");
    await expect(staff.getByTestId("objection-month").getByText(/^Post of /)).toHaveCount(1);
    await staff.getByRole("button", { name: en["objections.do.released"] }).click();
    await staff.getByRole("textbox", { name: en["objections.reason"] }).fill(REASON);
    await inspect(staff, "an objection to a month, to staff");
    await press(staff, en["payments.submit"]);
    await staff.getByRole("button", { name: en["objections.do.released"] }).last().click();
    await expect(staff.getByTestId("objection-note")).toHaveText(en["objections.done"]);
  });

  await test.step("what both read of the decision, and the money of it", async () => {
    await read();
    for (const page of [vera, ada]) await expect(month(page, 0)).toContainText(REASON);
    await inspect(ada, "a month with a decision, to its author");
    await paidOut(2);
  });
});
