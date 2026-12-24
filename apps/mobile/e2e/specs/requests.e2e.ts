// A request to work together: the sender chooses which of their numbers go
// with it, and both sides read what the hub counted at the sending.

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  follow,
  isolated,
  newProfile,
  openAccountPage,
  openApp,
  secondAccount,
  signedInAccount,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({ collaborations: true });

test("a person asks another to work together with their numbers, and both read them", async ({
  page,
  newContext,
  shoot,
}) => {
  test.slow();
  const button = (of: Page, name: string) => of.getByRole("button", { name, exact: true });
  const inspect = async (of: Page, name: string) => {
    for (const width of [360, 195]) {
      await of.setViewportSize({ width, height: 780 });
      await expectNoHorizontalOverflow(of, `${name} at ${width}`);
      await shoot(of, `${name} at ${width}`);
    }
    await walkScreen(of, name);
    await expectAccessible(of, name);
    await of.setViewportSize({ width: 360, height: 780 });
  };
  const ada = await signedInAccount(page, newProfile("Ada Author"));
  const words = "Ten long exposures of the harbour, taken on foot between ten at night and six.";
  await writePost(page, words);
  const { page: mira, profile } = await secondAccount(newContext, newProfile("Mira Maker"));
  await openAccountPage(mira, ada.handle);
  await follow(mira, ada);
  await openApp(mira, "/working-together");
  await button(mira, text("collaborations.from.open")).click();
  await button(mira, text("collaborations.from.everyone")).click();
  await expect(mira.getByTestId("announcements")).toHaveText(
    text("collaborations.fromNow.everyone"),
  );

  await openAccountPage(page, profile.handle);
  await page.getByRole("link", { name: text("collaborations.ask.open"), exact: true }).click();
  await page.getByTestId("ask-title").fill("Harbour");
  await page.getByTestId("ask-brief").fill("Ten photos of the harbour.");
  await button(page, text("collaborations.figures.open")).click();
  await button(page, text("collaborations.figures.followers")).click();
  await page.getByRole("button", { name: /Ten long exposures/ }).click();
  await inspect(page, "the numbers for a request");
  await button(page, text("collaborations.ask.send")).click();

  const seen = async (of: Page, name: string) => {
    const figures = of.getByTestId("request-figures");
    await expect(figures).toContainText(text("collaborations.figures.follow", { followers: 1 }));
    await expect(figures).toContainText(/Post 1: 0 likes, \d+ views?/);
    await inspect(of, name);
  };
  await seen(page, "a sent request with numbers");
  await openApp(mira, "/working-together");
  await seen(mira, "a received request with numbers");
  const title = isolated("Harbour");
  const post = text("collaborations.figures.openPostName", { number: 1, title });
  await mira.getByRole("link", { name: post, exact: true }).click();
  await expect(mira.getByText(words, { exact: true })).toBeVisible();
});
