// The way of two people from a request to work together to the published post
// and story, against the real hub: Vera asks, Ada accepts and writes the terms,
// both sign, Ada writes the post they agreed on, Vera asks for changes and then
// approves, and Ada publishes. Ada shares the post's likes and views, which
// both then read as the hub signed them. Then a story with a photo goes the
// same way.

import type { Page } from "@playwright/test";
import { scene } from "@whitespace/crypto/test-png";
import { expect, test } from "../fixtures";
import {
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectDrawn, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

// The hosted provider that takes the upload needs the hub at an origin of its own.
test.use({ collaborations: true, hubOrigin: "other" });

const TITLE = "The harbour at dusk";
const POST = "The last ferry leaves at nine.";
const FINAL = "The first ferry leaves at six, the last ferry at nine.";
const PIER = "The pier before sunrise.";

const press = (page: Page, name: string) => page.getByRole("button", { name, exact: true }).click();
const follow = (page: Page, name: string) => page.getByRole("link", { name, exact: true }).click();
/** What the open draft says of itself. The page of the parts stays below it. */
const stateOf = (page: Page) => page.getByTestId("request-draft").getByTestId("part-state");
const confirm = (page: Page, name: string) =>
  page.getByTestId("confirm").getByRole("button", { name, exact: true }).click();

test("two people agree on a post and a story, and each goes live as the other side approved it @desktop", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  await signedInAccount(page, newProfile("Vera Viewer"));
  const { page: ada, profile } = await secondAccount(newContext, newProfile("Ada Author"));
  /** Looks at a screen: in light and dark, with the keyboard, and with axe. */
  const inspect = async (on: Page, name: string) => {
    await expectNoHorizontalOverflow(on, name);
    await shoot(on, name);
    await walkScreen(on, name);
    await expectAccessible(on, name);
  };

  await openApp(ada, "/working-together");
  await press(ada, text("collaborations.from.open"));
  await press(ada, text("collaborations.from.everyone"));
  await expectAnnounced(ada, "announcements", text("collaborations.fromNow.everyone"));

  await openAccountPage(page, profile.handle);
  await follow(page, text("collaborations.ask.open"));
  await page.getByTestId("ask-title").fill(TITLE);
  await page.getByTestId("ask-brief").fill("One post about the harbour in the evening.");
  await inspect(page, "request to work together");
  await press(page, text("collaborations.ask.send"));
  await expect(page.getByTestId("request")).toContainText(TITLE);

  await openApp(ada, "/working-together");
  await press(ada, text("collaborations.acceptName", { title: isolated(TITLE) }));
  await follow(ada, text("collaborations.terms.openName", { title: isolated(TITLE) }));
  await press(ada, text("collaborations.write.first"));
  await ada.getByTestId("part-shows").fill("The harbour in the evening, with one ferry.");
  await ada.getByTestId("part-days").fill("14");
  await press(ada, text("collaborations.write.addPart"));
  const kinds = ada.getByTestId("part-kind").last();
  await kinds.getByText(text("collaborations.write.story"), { exact: true }).click();
  await ada.getByTestId("part-shows").last().fill("The pier in the morning.");
  await ada.getByTestId("part-days").last().fill("14");
  // So Ada decides alone when the figures are shared.
  await ada.getByRole("checkbox", { name: text("collaborations.terms.figuresYes") }).click();
  await inspect(ada, "form for the terms");
  await press(ada, text("collaborations.write.send", { number: 1 }));
  await press(ada, text("collaborations.sign.signVersion", { number: 1 }));
  await confirm(ada, text("collaborations.sign.sign"));
  await expectAnnounced(ada, "announcements", text("collaborations.sign.said", { number: 1 }));

  await openApp(page, "/working-together");
  await follow(page, text("collaborations.terms.openName", { title: isolated(TITLE) }));
  await inspect(page, "terms to sign");
  await press(page, text("collaborations.sign.signVersion", { number: 1 }));
  await confirm(page, text("collaborations.sign.sign"));
  await expect(page.getByText(text("collaborations.terms.holds"))).toBeVisible();

  await openApp(ada, new URL(ada.url()).pathname);
  await follow(ada, text("collaborations.parts.open"));
  const none = text("collaborations.parts.noDraft", { by: "you", who: "" });
  await expect(ada.getByTestId("part-state")).toHaveText([none, none]);
  const parts = new URL(ada.url()).pathname;
  await inspect(ada, "parts without a draft");
  const post = ada.getByTestId("part").first();
  await post.getByRole("link", { name: text("collaborations.parts.write") }).click();
  await ada.getByTestId("compose-text").fill(POST);
  await inspect(ada, "form for a draft");
  await press(ada, text("collaborations.draft.submit"));
  await expectAnnounced(ada, "announcements", text("collaborations.draft.submitted"));
  await expect(post.getByTestId("part-state")).toContainText("No answer by then counts as a yes.");
  await inspect(ada, "part with a draft that waits");

  await follow(page, text("collaborations.parts.open"));
  await expect(page.getByTestId("part-state").first()).toContainText(
    "The draft waits for your answer",
  );
  await follow(page, text("collaborations.parts.read"));
  await expect(page.getByText(POST)).toBeVisible();
  await inspect(page, "draft of the other side");
  await press(page, text("collaborations.draft.askChanges"));
  await page.getByTestId("draft-note").fill("Say when the first one leaves, too.");
  await inspect(page, "form for changes");
  await press(page, text("collaborations.draft.sendChanges"));
  // The form is gone, and the answer takes the focus.
  await expect(page.locator(":focus")).toContainText("You asked for changes");

  await openApp(ada, new URL(ada.url()).pathname);
  await expect(post.getByTestId("part-state")).toContainText("Say when the first one leaves, too.");
  await follow(ada, text("collaborations.parts.writeAnother"));
  await ada.getByTestId("compose-text").fill(FINAL);
  await press(ada, text("collaborations.draft.submit"));
  await expect(post.getByTestId("part-state")).toContainText("No answer by then counts as a yes.");
  // Nobody published anything so far.
  await openAccountPage(page, profile.handle);
  await expect(page.getByText(/last ferry/)).toHaveCount(0);

  await openApp(page, parts);
  await follow(page, text("collaborations.parts.read"));
  await expect(page.getByText(FINAL)).toBeVisible();
  await press(page, text("collaborations.draft.approve"));
  await inspect(page, "question before the approval");
  await confirm(page, text("collaborations.draft.approve"));
  await expectAnnounced(page, "announcements", text("collaborations.draft.approveSaid"));

  await openApp(ada, parts);
  await follow(ada, text("collaborations.parts.publish"));
  await press(ada, text("collaborations.draft.publish"));
  await inspect(ada, "question before the publication");
  await confirm(ada, text("collaborations.draft.publish"));
  await expect(stateOf(ada)).toContainText("Published on");
  await follow(ada, text("collaborations.draft.open"));
  await expect(ada.getByText(FINAL)).toBeVisible();
  await openAccountPage(page, profile.handle);
  await expect(page.getByText(FINAL)).toBeVisible();
  await press(page, text("like.toggle"));
  await expectAnnounced(page, "announcements", text("like.added"));

  await openApp(ada, parts);
  await press(ada, text("collaborations.figures.share"));
  await inspect(ada, "question before sharing the figures");
  await confirm(ada, text("collaborations.figures.share"));
  // How many views the hub has written by now is its own affair.
  const figures = /1 like, (no|\d+) views?.* and signed the numbers/;
  await expect(ada.getByTestId("part-figures")).toHaveText(figures);
  await openApp(page, parts);
  await expect(page.getByTestId("part-figures")).toHaveText(figures);
  await inspect(page, "part with its figures");

  await follow(ada, text("collaborations.parts.write"));
  const chooser = ada.waitForEvent("filechooser");
  await press(ada, text("storyWriter.addPhoto"));
  const buffer = Buffer.from(scene(640, 480, 0));
  await (await chooser).setFiles([{ name: "pier.png", mimeType: "image/png", buffer }]);
  await ada.getByTestId("story-photo").fill(PIER);
  await ada.getByTestId("story-words").fill("Five o'clock");
  await inspect(ada, "form for a draft of a story");
  await press(ada, text("collaborations.draft.submit"));
  await expect(ada.getByTestId("part-state").last()).toContainText(
    "No answer by then counts as a yes.",
  );

  await openApp(page, parts);
  await page
    .getByTestId("part")
    .last()
    .getByRole("link", { name: text("collaborations.parts.read") })
    .click();
  await expectDrawn(page, "draft-story", PIER);
  await inspect(page, "draft of a story of the other side");
  await press(page, text("collaborations.draft.approve"));
  await confirm(page, text("collaborations.draft.approve"));
  await expectAnnounced(page, "announcements", text("collaborations.draft.approveSaid"));

  await openApp(ada, parts);
  await ada
    .getByTestId("part")
    .last()
    .getByRole("link", { name: text("collaborations.parts.publish") })
    .click();
  await press(ada, text("collaborations.draft.publish"));
  await confirm(ada, text("collaborations.draft.publish"));
  await expect(stateOf(ada)).toContainText("Published on");
  await inspect(ada, "approved draft of a story that runs");
  await openAccountPage(page, profile.handle);
  await follow(page, text("stories.open"));
  await expectDrawn(page, "story", PIER);
});
