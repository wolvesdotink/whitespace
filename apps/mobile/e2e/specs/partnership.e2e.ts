// A partnership over a real hub and the double of its payment provider: an
// organisation pays a person for each month, and the person publishes for it.
// Both sides sign the terms, an owner pays for the first month, a post and a
// story count for it and say who paid, both pages show the other side as a
// partner, and the person ends it.
//
// No month ends here. apps/admin/e2e/whole-partnership.e2e.ts walks on from a
// paid month to the bank.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  openComposer,
  ownPost,
  postButton,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { acceptedRequest } from "../support/collaboration";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { answerProvider, providerOf } from "../support/provider";

test.use({
  collaborations: true,
  pages: true,
  payments: true,
  hubEnv: {
    WS_TEST_HUB_PAID_WORK: "yes",
    WS_TEST_HUB_VOICES: "yes",
    WS_TEST_HUB_PROVES_WEBSITES: "yes",
  },
});
// Two accounts, each made through onboarding, and an organisation. The
// walk takes about 31 seconds on a busy machine of 16 cores.
test.setTimeout(120_000);

const MUSEUM = "Harbour Museum";
const of = isolated(MUSEUM);
const payer = text("collaborations.terms.organisation", { name: of });
const TITLE = "Stories from the harbour";
const POST = "The ferry comes at half past two.";
const STORY = "Evening on the quay.";

const button = (page: Page, name: string) => page.getByRole("button", { name, exact: true });
const link = (page: Page, name: string) => page.getByRole("link", { name, exact: true });
const confirm = (page: Page, name: string) =>
  page.getByTestId("confirm").getByRole("button", { name, exact: true }).click();

async function inspect(page: Page, name: string): Promise<void> {
  await expectNoHorizontalOverflow(page, name);
  await walkScreen(page, name);
  await expectAccessible(page, name);
}

test("an organisation pays for a month, a post and a story count for it, both pages show the partner, and the person ends it", async ({
  page: vera,
  newContext,
  stack,
}) => {
  const provider = providerOf(stack);
  const [, { page: ada, profile }] = await Promise.all([
    signedInAccount(vera, newProfile("Vera Viewer")),
    secondAccount(newContext, newProfile("Ada Author")),
  ]);
  // With reduced motion a story waits, so none ends while the test goes on.
  for (const one of [vera, ada]) await one.emulateMedia({ reducedMotion: "reduce" });
  // Ada asks the organisation of Vera, which accepts.
  const { organisation: org, request } = await acceptedRequest(
    stack,
    { owner: vera, person: ada },
    { name: MUSEUM, title: TITLE },
  );

  await test.step("terms, signed by both", async () => {
    // The list of requests hands the form the title.
    await openApp(vera, `/working-together?organisation=${org}`);
    await link(vera, text("collaborations.terms.openName", { title: isolated(TITLE) })).click();
    await button(vera, text("collaborations.write.first")).click();
    await vera
      .getByTestId("terms-kind")
      .getByText(text("collaborations.write.monthly"), { exact: true })
      .click();
    await vera.getByTestId("part-shows").fill("A story from the harbour with a picture.");
    await vera.getByTestId("terms-fee").fill("250");
    await inspect(vera, "the form for a partnership");
    await button(vera, text("collaborations.write.send", { number: 1 })).click();
    const sign = text("collaborations.sign.signVersion", { number: 1 });
    await button(vera, sign).click();
    await confirm(vera, text("collaborations.sign.sign"));
    await expect(button(vera, sign)).toHaveCount(0);

    await openApp(ada, `/request-terms/${request}`);
    await expect(button(ada, sign)).toBeVisible();
    await inspect(ada, "the terms of a partnership");
    await button(ada, sign).click();
    await confirm(ada, text("collaborations.sign.sign"));
    await expect(ada.getByText(text("collaborations.terms.holds"))).toBeVisible();
    await link(ada, text("collaborations.partnership.open")).click();
    await expect(ada.getByTestId("partnership-state")).toContainText(
      text("collaborations.partnership.canPay", { who: payer }),
    );
  });

  const parts = `/request-parts/${request}`;
  const month = (page: Page) => page.getByTestId("partnership-month");
  await test.step("the first month, paid once the provider checked the organisation", async () => {
    await openApp(vera, `${parts}?organisation=${org}`);
    await expect(vera.getByTestId("payer-set-up")).toContainText(
      text("collaborations.payer.not_begun", { organisation: of }),
    );
    await answerProvider(vera, org);
    await expect(vera.getByTestId("receiving")).toBeVisible();
    await provider("events");
    await openApp(vera, `${parts}?organisation=${org}`);
    const state = vera.getByTestId("partnership-state");
    await expect(state).toHaveText(text("collaborations.partnership.notPaid"));
    await button(vera, text("collaborations.partnership.pay", { amount: "€250.00" })).click();
    await expect(vera.getByTestId("confirm-question")).toContainText(
      text("collaborations.partnership.means", { organisation: of, amount: "€250.00" }),
    );
    await inspect(vera, "the question before the payment");
    await confirm(vera, text("collaborations.money.goOn"));
    await button(vera, "Pay").click();
    await expect(vera.getByText(text("collaborations.money.justPaid"))).toBeVisible();
    await provider("events");
    await button(vera, text("money.payment.check")).click();
    await expect(state).toHaveText(text("collaborations.partnership.running"));
    await expect(month(vera)).toContainText(
      text("collaborations.partnership.published", { count: 0, over: "no" }),
    );
  });

  await test.step("each side shows the other as a partner", async () => {
    await openApp(ada, parts);
    for (const page of [vera, ada]) {
      await page.getByRole("checkbox").click();
      await expect(page.getByRole("checkbox")).toBeChecked();
    }
    await inspect(vera, "a paid month, to the side that pays");
    await inspect(ada, "a paid month, to its author");
  });

  await test.step("a post and a story for the month", async () => {
    const choose = async () => {
      await button(ada, text("collaborations.partnership.change")).click();
      await button(ada, MUSEUM).click();
      await expect(ada.getByTestId("meaning-partnership")).toHaveText(
        text("collaborations.partnership.chosenMeans", { name: of }),
      );
    };
    await openApp(ada);
    await openComposer(ada);
    await ada.getByTestId("compose-text").fill(POST);
    await choose();
    await inspect(ada, "the composer with a partnership");
    await postButton(ada).click();
    await expect(ownPost(ada, POST)).toBeVisible({ timeout: 20_000 });

    await openApp(ada, "/new-story");
    await ada.getByRole("textbox").first().fill(STORY);
    await choose();
    await inspect(ada, "the story writer with a partnership");
    await button(ada, text("storyWriter.publish")).click();
    await expect(ada.getByTestId("story")).toContainText(STORY);
  });

  await test.step("what others see", async () => {
    const paidBy = text("advertising.paidBy", { name: of });
    await openAccountPage(vera, profile.handle);
    await expect(vera.getByTestId("shown-partner")).toContainText(MUSEUM);
    await expect(vera.getByText(POST, { exact: true })).toBeVisible();
    await expect(vera.getByTestId("advertising")).toHaveText(paidBy);
    await inspect(vera, "a profile with a partner");
    await link(vera, text("stories.open")).click();
    await expect(vera.getByTestId("story")).toContainText(STORY);
    await expect(vera.getByTestId("story-advertising")).toHaveText(paidBy);

    await openApp(ada, `/organisation-page/${org}`);
    await expect(ada.getByTestId("shown-partner")).toContainText(profile.name);
    await inspect(ada, "a public page with a partner");
  });

  await test.step("the end", async () => {
    await openApp(ada, parts);
    await expect(month(ada)).toContainText(
      text("collaborations.partnership.published", { count: 2, over: "no" }),
    );
    await button(ada, text("collaborations.partnership.end")).click();
    await inspect(ada, "the question before the end");
    await confirm(ada, text("collaborations.partnership.end"));
    await expect(ada.getByTestId("partnership-state")).toContainText(
      text("collaborations.partnership.ended", { by: "you", who: payer }) +
        text("collaborations.partnership.ending"),
    );
    await openApp(vera, `${parts}?organisation=${org}`);
    await expect(vera.getByTestId("partnership-state")).toContainText(
      text("collaborations.partnership.ending"),
    );
    await inspect(vera, "a partnership that ends");
  });
});
