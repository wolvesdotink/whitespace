// A post and a story with a video each as parts of a collaboration, against
// the real hub: Ada submits them, Vera plays each draft on her own device
// before she approves it, and each goes live with the files it already has.
// Both signed the terms in the test's process; `working-together` walks them.

import { randomBytes } from "node:crypto";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { loadCrypto, systemClock } from "@whitespace/crypto";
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
import { agreedTerms, answered } from "../support/collaboration";
import { ownAuthor } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { expectAnnounced } from "../support/live";
import { text } from "../support/messages";

test.use({ collaborations: true, recordings: true, hubOrigin: "other" });

const press = (page: Page, name: string) => page.getByRole("button", { name, exact: true }).click();
const confirm = (page: Page, name: string) =>
  page.getByTestId("confirm").getByRole("button", { name, exact: true }).click();
const fixture = (name: string) => join(appDir, "../../crates/ws-video/tests/fixtures", name);

test("a video is played by the other side before it is approved, and goes live as it is", async ({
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
  const crypto = await loadCrypto();
  const owner = await ownAuthor(vera, crypto, stack);
  const person = await ownAuthor(ada, crypto, stack);
  await answered(
    owner.client.put("/collaborations/requests-from", { body: { requests_from: "everyone" } }),
  );
  const title = "The harbour at dusk";
  const asked = { account: owner.session.accountText, title, brief: "A post and a story." };
  const { id: request } = await answered(
    person.client.post("/collaborations/requests", {
      body: { ...asked, creation_key: randomBytes(16).toString("hex") },
    }),
  );
  await answered(
    owner.client.post("/collaborations/requests/{id}/accept", { path: { id: request } }),
  );
  const part = { by: "first", last_day: Math.floor(systemClock() / 86_400) + 14 } as const;
  await agreedTerms(
    { organisation: null, request, owner, person },
    {
      ...{ owner: "first", answer_days: 3, change_rounds: 1, public_days: 30 },
      ...{ shares_figures: false, title, agreed: "", note: "" },
      parts: [
        { ...part, kind: "post", shows: "The harbour in the evening." },
        { ...part, kind: "story", shows: "The pier in the morning." },
      ],
    },
  );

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
  ].entries()) {
    const name = index === 0 ? "a post" : "a story";
    const link = (on: Page, id: "write" | "read" | "publish") =>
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
    await ada.getByRole("checkbox", { name: text("compose.recording.rights") }).click();
    await ada.getByTestId(body).fill(says);
    await shoot(ada, `form for a draft of ${name} with a video`);
    await press(ada, text("collaborations.draft.submit"));
    // The hub checks the video first, and the app asks again by itself.
    await expect(ada.getByTestId("part-state").nth(index)).toContainText(
      "No answer by then counts as a yes.",
      { timeout: 60_000 },
    );
    expect(uploads).toHaveLength(submitted);

    await openApp(vera, parts);
    await link(vera, "read");
    const approve = vera.getByRole("button", {
      name: text("collaborations.draft.approve"),
      exact: true,
    });
    await expect(approve).toBeVisible({ timeout: 20_000 });
    await expectNoHorizontalOverflow(vera, `draft of ${name} with a video`);
    await shoot(vera, `draft of ${name} with a video`);
    await walkScreen(vera, `draft of ${name} with a video`);
    await expectAccessible(vera, `draft of ${name} with a video`);
    await press(vera, text("recording.play"));
    await plays(vera, "request-draft");
    // The frame of a story leaves room for each control.
    for (const control of ["recording.soundOff", "recording.fullScreen"] as const)
      await expect(vera.getByRole("button", { name: text(control), exact: true })).toBeInViewport({
        ratio: 1,
      });
    await shoot(vera, `draft of ${name} whose video plays`);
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
  await expect(vera.getByText("The last ferry leaves at nine.")).toBeVisible();
  await press(vera, text("recording.play"));
  await expect
    .poll(() => vera.locator("video").evaluate((video: HTMLVideoElement) => video.currentTime))
    .toBeGreaterThan(0);
  await vera.getByRole("link", { name: text("stories.open") }).click();
  await press(vera, text("stories.play"));
  await plays(vera, "story");
});
