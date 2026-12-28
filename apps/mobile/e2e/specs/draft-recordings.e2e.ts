// A post and a story with a video each and a post with a sound as parts of a
// collaboration, against the real hub: Ada submits them, Vera asks for other
// words, and the next draft sends no file again. Vera plays each on her own
// device before she approves it, and each goes live with the files it has.
// Both signed the terms in the test's process; `working-together` walks them.

import { join } from "node:path";
import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import { appDir } from "../harness/paths";
import {
  newProfile,
  openAccountPage,
  openApp,
  secondAccount,
  signedInAccount,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { agreedParts } from "../support/collaboration";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test.use({ collaborations: true, recordings: true, hubOrigin: "other" });

const press = (page: Page, name: string) => page.getByRole("button", { name, exact: true }).click();
const confirm = (page: Page, name: string) =>
  page.getByTestId("confirm").getByRole("button", { name, exact: true }).click();
const fixture = (name: string) => join(appDir, "../../crates/ws-video/tests/fixtures", name);

test("a video or a sound is played by the other side before it is approved, and goes live as it is", async ({
  page: vera,
  newContext,
  stack,
  shoot,
}) => {
  test.slow();
  await signedInAccount(vera, newProfile("Vera Viewer"));
  const { page: ada, profile } = await secondAccount(newContext, newProfile("Ada Author"));
  // A story plays by itself otherwise.
  await vera.emulateMedia({ reducedMotion: "reduce" });
  const request = await agreedParts(stack, { owner: vera, person: ada }, "The harbour at dusk", [
    { kind: "post", shows: "The harbour in the evening." },
    { kind: "story", shows: "The pier in the morning." },
    { kind: "post", shows: "The harbour, to listen to." },
  ]);

  const parts = `/request-parts/${request}`;
  const uploads: string[] = [];
  ada.on("request", (sent) => {
    if (sent.method() === "POST" && sent.url().endsWith("/v1/uploads")) uploads.push(sent.url());
  });
  const at = (on: Page, scope: string) => on.getByTestId(scope).locator("video");
  const plays = (on: Page, scope: string) =>
    expect
      .poll(() => at(on, scope).evaluate((video: HTMLVideoElement) => video.currentTime))
      .toBeGreaterThan(0);

  for (const [index, { add, file, words, body, says, submitted }] of [
    {
      ...{ add: "compose-add-recording", file: "with_udta.mp4", words: "A test pattern moves." },
      ...{ body: "compose-text", says: "The last ferry leaves at nine.", submitted: 2 },
    },
    {
      ...{ add: "story-add-video", file: "portrait.mp4", words: "Coloured bars that move." },
      ...{ body: "story-words", says: "Five o'clock", submitted: 4 },
    },
    {
      ...{ add: "compose-add-recording", file: "sound.m4a", words: "The harbour at night" },
      ...{ body: "compose-text", says: "Listen to the last ferry.", submitted: 5 },
    },
  ].entries()) {
    const name =
      ["a post with a video", "a story with a video", "a post with a sound"][index] ?? "";
    const link = (on: Page, id: "write" | "writeAnother" | "read" | "publish") =>
      on
        .getByTestId("part")
        .nth(index)
        .getByRole("link", { name: text(`collaborations.parts.${id}`) })
        .click();
    await openApp(ada, parts);
    await link(ada, "write");
    const chooser = ada.waitForEvent("filechooser");
    await ada.getByTestId(add).press("Enter");
    await (await chooser).setFiles(fixture(file));
    await ada.getByTestId("compose-recording-words").fill(words);
    const rights = ada.getByRole("checkbox", { name: text("compose.recording.rights") });
    await rights.click();
    await ada.getByTestId(body).fill("Not yet.");
    await shoot(ada, `form for a draft of ${name}`);
    const submit = async () => {
      await press(ada, text("collaborations.draft.submit"));
      // The hub checks the file first, and the app asks again by itself.
      await expect(ada.getByTestId("part-state").nth(index)).toContainText(
        "No answer by then counts as a yes.",
        { timeout: 60_000 },
      );
      expect(uploads).toHaveLength(submitted);
    };
    await submit();

    await openApp(vera, parts);
    await link(vera, "read");
    await press(vera, text("collaborations.draft.askChanges"));
    await vera.getByTestId("draft-note").fill("Say when the last one leaves.");
    await press(vera, text("collaborations.draft.sendChanges"));
    const asked = (on: Page) =>
      expect(on.getByTestId("request-draft").getByTestId("part-state")).toContainText("Say when");
    await asked(vera);
    // The form still holds the file, its words and the tick, and uploads nothing again.
    await link(ada, "read");
    await asked(ada);
    await ada.goBack();
    await link(ada, "writeAnother");
    await expect(ada.getByTestId("compose-recording-words")).toHaveValue(words);
    await expect(rights).toBeChecked();
    await ada.getByTestId(body).fill(says);
    await submit();

    await openApp(vera, parts);
    await link(vera, "read");
    const approve = vera.getByRole("button", {
      name: text("collaborations.draft.approve"),
      exact: true,
    });
    await expect(approve).toBeVisible({ timeout: 20_000 });
    await expectNoHorizontalOverflow(vera, `draft of ${name}`);
    await shoot(vera, `draft of ${name}`);
    await walkScreen(vera, `draft of ${name}`);
    await expectAccessible(vera, `draft of ${name}`);
    await press(vera, text("recording.play"));
    await plays(vera, "request-draft");
    // The frame of a story leaves room for each control.
    const controls = ["recording.soundOff", "recording.fullScreen"] as const;
    for (const control of controls.slice(0, index < 2 ? 2 : 1))
      await expect(vera.getByRole("button", { name: text(control), exact: true })).toBeInViewport({
        ratio: 1,
      });
    await shoot(vera, `draft of ${name} that plays`);
    await approve.click();
    await confirm(vera, text("collaborations.draft.approve"));
    await expectAnnounced(vera, "announcements", text("collaborations.draft.approveSaid"));

    await openApp(ada, parts);
    await link(ada, "publish");
    await press(ada, text("collaborations.draft.publish"));
    await confirm(ada, text("collaborations.draft.publish"));
    await expect(ada.getByTestId("request-draft").getByTestId("part-state")).toContainText(
      "Published on",
    );
    expect(uploads).toHaveLength(submitted);
  }

  await openAccountPage(vera, profile.handle);
  await expect(vera.getByText("Listen to the last ferry.")).toBeVisible();
  await expect(vera.getByText("The last ferry leaves at nine.")).toBeVisible();
  const start = vera.getByRole("button", { name: text("recording.play"), exact: true });
  // The newest first: the sound stands above.
  await start.last().click();
  await expect
    .poll(() =>
      vera
        .locator("video")
        .last()
        .evaluate((video: HTMLVideoElement) => video.currentTime),
    )
    .toBeGreaterThan(0);
  await vera.getByRole("link", { name: text("stories.open") }).click();
  // The page behind has a "Play" too.
  await expect(vera.getByTestId("story")).toBeVisible();
  await press(vera, text("stories.play"));
  await plays(vera, "story");
});
