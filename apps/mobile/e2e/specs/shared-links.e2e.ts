// An address somebody shared, opened in a browser without an account, against
// a real hub: what it shows verifies, nothing of it stays in the browser, and
// signing in from there leads back to it.

import type { Request } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  chooseProfile,
  confirmRecovery,
  createAccount,
  newProfile,
  openApp,
  writePost,
} from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { hubAccountOf, hubPostIds } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { stored } from "../support/storage";

test("a shared page and a shared post open without an account @desktop", async ({
  page,
  newContext,
  stack,
  shoot,
}) => {
  const author = await (await newContext()).newPage();
  const profile = newProfile("Ada Author");
  await openApp(author);
  await createAccount(author);
  const phrase = await confirmRecovery(author);
  await chooseProfile(author, profile);
  await writePost(author, "Low tide at seven.");
  const account = await hubAccountOf(stack.hubUrl, profile.handle);
  const [post = ""] = await hubPostIds(stack.hubUrl, account);

  const reads: Request[] = [];
  page.on("request", (request) => {
    const { pathname } = new URL(request.url());
    if (/^\/(profiles|posts|comments|directory)\//.test(pathname)) reads.push(request);
  });
  for (const address of [`/u/${profile.handle}`, `/post-comments/${post}`]) {
    await openApp(page, address);
    await expect(page.getByText("Low tide at seven.")).toBeVisible();
    await expect(page.getByTestId("visitor-line")).toBeVisible();
    await shoot(page, address.slice(1, 6));
    await walkScreen(page, address);
    await expectNoHorizontalOverflow(page, address);
    await expectAccessible(page, address);
    expect(await stored(page)).toEqual({ keys: [], onboardingStep: null, entries: [], cached: [] });
  }
  // What Chromium sends for `cache: "no-store"`, which also keeps its cache from the answer.
  expect(reads).not.toEqual([]);
  for (const read of reads) {
    expect((await read.allHeaders())["cache-control"], read.url()).toBe("no-cache");
  }

  await page.getByRole("link", { name: "sign in", exact: true }).click();
  await page.getByTestId("sign-in-handle").fill(profile.handle);
  await page.getByTestId("phrase").fill(phrase);
  await page.getByRole("button", { name: text("signIn.submit") }).click();
  await expect(page.getByTestId("comment-writer")).toBeVisible();
  await expect(page.getByText("Low tide at seven.")).toBeVisible();
  await expect(page).toHaveURL(`/post-comments/${post}`);
});
