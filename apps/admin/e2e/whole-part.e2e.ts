// Paid work from the request to the payout, in the people's app and the staff
// app against one real hub. The payment provider is a double, as in
// whole-payment.e2e.ts. An organisation pays for two posts. The first runs its
// seven days, and its money reaches the bank of whoever wrote it a week later,
// since a new bank account waits 14 days. To the second the organisation
// objects, and staff give the money back.
//
// The project had a third member before it had a price, so it becomes public
// seven days after the price and not with the first post. That day, the end of
// the time to object and the day of the figures pass in one step of the
// provider's clock.

import { randomBytes } from "node:crypto";
import type { Page } from "@playwright/test";
import { systemClock } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import en from "../../../packages/i18n/messages/admin/en.json";
import {
  isolated,
  newProfile,
  openAccountPage,
  openApp,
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

test.use({ people: true, viewport: { width: 360, height: 780 } });

const MUSEUM = "Harbour Museum";
const TITLE = "Posts from the harbour";
const POSTS = ["The first ferry leaves at six.", "The pier is closed on Monday."] as const;
const OBJECTION = "It does not name the museum.";
const ANSWER = "The terms ask for the pier alone.";
const REASON = "The terms name the museum.";
const of = isolated(MUSEUM);
const payer = text("collaborations.terms.organisation", { name: of });

const follow = (page: Page, name: string) => page.getByRole("link", { name, exact: true }).click();
const confirm = (page: Page, name: string) =>
  page.getByTestId("confirm").getByRole("button", { name, exact: true }).click();
const part = (page: Page, at: number) => page.getByTestId("part").nth(at);

async function inspect(page: Page, name: string): Promise<void> {
  await expectNoHorizontalOverflow(page, name);
  await walkScreen(page, name);
  await expectAccessible(page, name);
}

test("an organisation pays for two posts: one is paid out after two weeks, with its figures and a public project, and the money for the other goes back after an objection", async ({
  page: vera,
  admin,
  newContext,
}) => {
  const { stack } = admin;
  const provider = providerOf(stack);
  const staff = await (await newContext()).newPage();
  await staff.setViewportSize({ width: 1280, height: 800 });
  const [{ page: ada, profile }] = await Promise.all([
    secondAccount(newContext, newProfile("Ada Author")),
    signedInAccount(vera, newProfile("Vera Viewer")),
    signInMember(staff, admin, ["finance"]),
  ]);
  const accepted = await acceptedRequest(
    stack,
    { owner: vera, person: ada },
    { name: MUSEUM, title: TITLE },
  );
  const { crypto, organisation, request, person } = accepted;
  /** Lets time pass. Answers what Ada has at the provider, and what the comparison found. */
  const later = async (seconds: number) => {
    const { balances, faults } = await provider(`later/${seconds}`);
    return { balance: balances[person.account], faults };
  };

  // Both signed terms without a price, and a third account is in the project.
  const project = await agreedTerms(accepted, {
    ...{ title: TITLE, owner: "first", agreed: "", note: "" },
    ...{ answer_days: 7, change_rounds: 1, public_days: 90, shares_figures: true },
    parts: ["The first ferry.", "The pier."].map((shows) => ({
      ...({ kind: "post", by: "first", shows } as const),
      last_day: Math.floor(systemClock() / DAY) + 14,
    })),
  });
  if (project === null) throw new Error("the terms founded no project");
  const third = await imageAuthor(
    crypto,
    { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") },
    { handle: `third${randomBytes(4).toString("hex")}`, name: "Third Member" },
  );
  const invited = await answered(
    person.client.post("/projects/{id}/invitations", {
      path: { id: project },
      body: { account: third.account, role: "contributor" },
    }),
  );
  await answered(
    third.client.post("/projects/{id}/invitations/{invitation_id}/accept", {
      path: { id: project, invitation_id: invited.id },
    }),
  );

  const parts = `/request-parts/${request}`;
  const own = `${parts}?organisation=${organisation}`;
  await test.step("a price in the terms, signed by both", async () => {
    await openApp(ada, `/request-terms/${request}`);
    await press(ada, text("collaborations.write.new"));
    await ada.getByTestId("part-price").first().fill("300");
    await ada.getByTestId("part-price").last().fill("200");
    await inspect(ada, "the form for terms with prices");
    await press(ada, text("collaborations.write.send", { number: 2 }));
    const sign = text("collaborations.sign.signVersion", { number: 2 });
    await press(ada, sign);
    await confirm(ada, text("collaborations.sign.sign"));
    await expect(ada.getByRole("button", { name: sign, exact: true })).toHaveCount(0);
    await openApp(vera, `/request-terms/${request}?organisation=${organisation}`);
    await expect(vera.getByRole("button", { name: sign, exact: true })).toBeVisible();
    await expect(vera.getByTestId("payer-set-up")).toContainText(
      text("collaborations.payer.signs"),
    );
    await inspect(vera, "terms with prices, to the side that pays");
    await press(vera, sign);
    await confirm(vera, text("collaborations.sign.sign"));
    await expect(vera.getByText(text("collaborations.terms.holds"))).toBeVisible();
  });

  await test.step("both parts, paid once the provider checked the organisation", async () => {
    await openApp(vera, own);
    const setUp = vera.getByTestId("payer-set-up");
    await expect(setUp).toContainText(text("collaborations.payer.not_begun", { organisation: of }));
    await inspect(vera, "parts to pay for, before the setup");
    await follow(vera, text("collaborations.payer.open"));
    await expect(vera).toHaveURL(new RegExp(`/organisation-money/${organisation}$`));
    await answerProvider(vera, organisation);
    await expect(vera.getByTestId("receiving")).toBeVisible();
    await provider("events");
    await openApp(vera, own);
    await expect(part(vera, 0)).toBeVisible();
    await expect(setUp).toHaveCount(0);
    for (const [at, amount] of ["€300.00", "€200.00"].entries()) {
      const label = text("collaborations.money.pay", { amount });
      await press(vera, text("collaborations.money.ofPart", { number: at + 1, label }));
      await expect(vera.getByTestId("confirm-question")).toContainText(
        `${of} pays ${amount} for this part.`,
      );
      if (at === 0) await inspect(vera, "the question before a part is paid");
      await confirm(vera, text("collaborations.money.goOn"));
      await press(vera, "Pay");
      await expect(vera.getByText(text("collaborations.money.justPaid"))).toBeVisible();
      await provider("events");
      const check = text("money.payment.check");
      await press(vera, text("collaborations.money.ofPart", { number: at + 1, label: check }));
      await expect(part(vera, at)).toContainText(
        "This part is paid, and Whitespace holds the money.",
      );
    }
  });

  await test.step("a draft of each, approved and published", async () => {
    await openApp(ada, parts);
    for (const [at, post] of POSTS.entries()) {
      await part(ada, at)
        .getByRole("link", { name: text("collaborations.parts.write") })
        .click();
      await ada.getByTestId("compose-text").fill(post);
      if (at === 0) await inspect(ada, "the form for a draft of a paid part");
      await press(ada, text("collaborations.draft.submit"));
      await expect(part(ada, at).getByTestId("part-state")).toContainText("The draft waits");
    }
    for (const at of POSTS.keys()) {
      await openApp(vera, own);
      await part(vera, at)
        .getByRole("link", { name: text("collaborations.parts.read") })
        .click();
      await press(vera, text("collaborations.draft.approve"));
      await confirm(vera, text("collaborations.draft.approve"));
      await expect(vera.getByTestId("request-draft").getByTestId("part-state")).toContainText(
        "You approved the draft",
      );
      await openApp(ada, parts);
      await part(ada, at)
        .getByRole("link", { name: text("collaborations.parts.publish") })
        .click();
      await press(ada, text("collaborations.draft.publish"));
      await confirm(ada, text("collaborations.draft.publish"));
      await expect(ada.getByTestId("request-draft").getByTestId("part-state")).toContainText(
        "Published on",
      );
    }
    await openAccountPage(vera, profile.handle);
    for (const post of POSTS) await expect(vera.getByText(post, { exact: true })).toBeVisible();
    const paidBy = text("advertising.paidBy", { name: of });
    await expect(vera.getByTestId("advertising")).toHaveText([paidBy, paidBy]);
  });

  await test.step("an objection to the second, its answer and the decision", async () => {
    await openApp(vera, own);
    const label = text("collaborations.objection.object", { of: "part" });
    await follow(vera, text("collaborations.money.ofPart", { number: 2, label }));
    await vera.getByTestId("objection-text").fill(OBJECTION);
    await inspect(vera, "the form for an objection");
    await press(vera, text("collaborations.objection.send"));
    await confirm(vera, text("collaborations.objection.send"));
    await expect(part(vera, 1)).toContainText(OBJECTION);

    await openApp(ada, parts);
    await expect(part(ada, 1)).toContainText(OBJECTION);
    await inspect(ada, "parts with an objection to one");
    const answer = text("collaborations.objection.answer");
    await follow(ada, text("collaborations.money.ofPart", { number: 2, label: answer }));
    await ada.getByTestId("objection-text").fill(ANSWER);
    await inspect(ada, "the form for the answer");
    await press(ada, text("collaborations.objection.sendAnswer"));
    await confirm(ada, text("collaborations.objection.sendAnswer"));
    await expect(part(ada, 1)).toContainText(ANSWER);

    await link(staff, en["payments.title"]).click();
    await staff.getByTestId("objections").getByRole("link").click();
    const said = staff.getByTestId("objection-said");
    await expect(said).toContainText(OBJECTION);
    await expect(said).toContainText(ANSWER);
    await expect(staff.getByTestId("objection-agreed")).toContainText("The pier.");
    await expect(staff.getByText(POSTS[1]).first()).toBeVisible();
    await staff.getByRole("button", { name: en["objections.do.returned"] }).click();
    await staff.getByRole("textbox", { name: en["objections.reason"] }).fill(REASON);
    await inspect(staff, "an objection to a part, to staff");
    await press(staff, en["payments.submit"]);
    await staff.getByRole("button", { name: en["objections.do.returned"] }).last().click();
    await expect(staff.getByTestId("objection-note")).toHaveText(en["objections.done"]);
    expect(await later(HOUR)).toEqual({ balance: 0, faults: [] });
  });

  /** Both pages of the parts, read anew. */
  const read = () => Promise.all([openApp(vera, own), openApp(ada, parts)]);
  const about = `/project/${project}`;
  await test.step("what both read of the decision", async () => {
    await read();
    for (const [page, who] of [
      [vera, of],
      [ada, payer],
    ] as const) {
      await expect(part(page, 1)).toContainText(REASON);
      await expect(part(page, 1)).toContainText(text("collaborations.money.returned", { who }));
      await expect(part(page, 0)).toContainText("Whitespace holds the money");
    }
    await inspect(vera, "parts with a decision, to the side that paid");
    // Whoever owns the organisation keeps a receipt of each payment.
    await openApp(vera, `/organisation/${organisation}`);
    await follow(vera, text("money.paid.title"));
    const payment = vera.getByTestId("payment").filter({ hasText: "The pier." });
    await expect(payment).toContainText("€200.00");
    await expect(payment).toContainText("All of it went back to the side that paid.");
    await payment.getByRole("button", { name: /^Receipt: / }).click();
    await expect(payment).toContainText(`Paid by ${isolated(`${MUSEUM} (${organisation})`)}`);
    await expect(payment).toContainText(text("money.paid.noInvoice"));
    await inspect(vera, "what the organisation paid, with a receipt");
    // Its first paid part is live, and the third member has the seven days.
    await openApp(ada, about);
    await expect(ada.getByText(/its first paid part is live/)).toBeVisible();
  });

  await test.step("seven days later: the money, the figures and the project", async () => {
    await later(7 * DAY);
    await read();
    await expect(part(vera, 0)).toContainText("This part is done");
    await expect(part(ada, 0)).toContainText(
      text("collaborations.money.released", { by: "you", who: "" }),
    );
    for (const page of [vera, ada]) {
      await expect(part(page, 0).getByTestId("part-figures")).toContainText("signed the numbers");
    }
    await inspect(ada, "a part that is done, with its figures");
    await openApp(ada, about);
    await expect(ada.getByText(text("project.isPublic"))).toBeVisible();
    // The worker looks at the money again within the hour. It is €300.00 less
    // the commission of €30.00 and the fee of €4.75, and waits: the bank account is new.
    expect(await later(HOUR)).toEqual({ balance: 26_525, faults: [] });
    await openApp(ada, "/receive-money");
    await expect(ada.getByTestId("new-bank")).toBeVisible();
  });

  await test.step("seven more days later: the payout", async () => {
    expect(await later(7 * DAY)).toEqual({ balance: 0, faults: [] });
    await openApp(ada, "/receive-money");
    const payouts = ada.getByTestId("payouts");
    await expect(payouts).toContainText("€265.25");
    await expect(payouts).toContainText(text("money.payouts.in_transit"));
    // The second look, since the first allows for what is on its way.
    expect(await later(HOUR)).toEqual({ balance: 0, faults: [] });
  });
});
