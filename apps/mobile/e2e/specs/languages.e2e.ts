import { expect, test } from "../fixtures";
import {
  appReady,
  chooseProfile,
  confirmRecovery,
  createAccount,
  expectProfileHeader,
  newProfile,
  openApp,
  openComposer,
  openProfile,
  openTab,
  postButton,
  signedInAccount,
  uniqueHandle,
} from "../support/app";
import { expectNoHorizontalOverflow } from "../support/checks";
import { text } from "../support/messages";

test.describe("in German", () => {
  test.use({ locale: "de-DE" });

  test("onboarding reads in German and fits 360 wide", async ({ page, shoot }) => {
    const de = "de" as const;
    await page.goto("/");
    await appReady(page);
    await expect(page.locator("html")).toHaveAttribute("lang", "de");
    await expect(
      page.getByRole("heading", { name: text("welcome.title", undefined, de) }),
    ).toBeVisible();
    await expectNoHorizontalOverflow(page, "welcome");
    await shoot(page, "welcome");
    await page.getByRole("link", { name: text("welcome.signIn", undefined, de) }).click();
    await expect(page.getByTestId("sign-in-passkey")).toBeVisible();
    await expectNoHorizontalOverflow(page, "ways to sign in");
    await shoot(page, "ways to sign in");
    await page.getByRole("link", { name: text("passkey.signIn.words", undefined, de) }).click();
    await expect(page.getByTestId("sign-in")).toBeVisible();
    await expectNoHorizontalOverflow(page, "sign in");
    await shoot(page, "sign in");
    await page.getByRole("button", { name: text("common.back", undefined, de) }).click();
    await expect(page.getByTestId("sign-in-passkey")).toBeVisible();
    await page.getByRole("button", { name: text("common.back", undefined, de) }).click();
    await page.getByRole("button", { name: text("welcome.create", undefined, de) }).click();
    await expect(page.getByTestId("profile-handle")).toBeVisible({ timeout: 30_000 });
    await expectNoHorizontalOverflow(page, "profile step");
    await shoot(page, "profile step");
    const profile = newProfile("Jördis Übermaß-Beispielname");
    await page.getByTestId("profile-handle").fill(profile.handle);
    await page.getByTestId("profile-name").fill(profile.name);
    await page.getByRole("button", { name: text("profileSetup.save", undefined, de) }).click();
    await page.getByRole("button", { name: text("recovery.show", undefined, de) }).click();
    await expectNoHorizontalOverflow(page, "recovery");
    await shoot(page, "recovery");
    await page.getByRole("button", { name: text("recovery.written", undefined, de) }).click();
    await expectNoHorizontalOverflow(page, "recovery check");
    await shoot(page, "recovery check");
    await page.getByRole("button", { name: text("recovery.again", undefined, de) }).click();
    await page.getByRole("button", { name: text("recovery.hide", undefined, de) }).click();
    await confirmRecovery(page, de);
    await openProfile(page, de);
    await expectProfileHeader(page, profile);
    await expectNoHorizontalOverflow(page, "profile");
    await shoot(page, "profile");
  });
});

test("a right-to-left name shows in full and fits 360 wide", async ({ page, shoot }) => {
  const profile = { handle: uniqueHandle(), name: "ليلى نموذج من مدينة بعيدة جداً" };
  await page.goto("/");
  await appReady(page);
  await page.getByRole("button", { name: text("welcome.create") }).click();
  await expect(page.getByTestId("profile-handle")).toBeVisible({ timeout: 30_000 });
  await page.getByTestId("profile-handle").fill(profile.handle);
  await page.getByTestId("profile-name").fill(profile.name);
  await expectNoHorizontalOverflow(page, "profile step");
  await shoot(page, "profile step");
  await page.getByRole("button", { name: text("profileSetup.save") }).click();
  await confirmRecovery(page);
  await openProfile(page);
  await expectProfileHeader(page, profile);
  await expectNoHorizontalOverflow(page, "profile");
  await shoot(page, "profile");
});

test.describe("the feed screens in German", () => {
  test.use({ locale: "de-DE" });

  test("posting, Explore and the lists read in German and fit 360 wide", async ({
    page,
    shoot,
  }) => {
    const de = "de" as const;
    await openApp(page);
    await createAccount(page, de);
    await chooseProfile(page, newProfile("Jördis Übermaß-Beispielname"), de);
    await confirmRecovery(page, de);
    await expect(
      page.getByRole("heading", { name: text("feed.title", undefined, de) }),
    ).toBeVisible();
    await expect(page).toHaveTitle(text("tabs.home", undefined, de));
    await expectNoHorizontalOverflow(page, "home");
    await shoot(page, "home");

    await openTab(page, "tabs.create", de);
    await expect(
      page.getByRole("heading", { name: text("compose.title", undefined, de) }),
    ).toBeVisible();
    await expect(
      page.getByText(text("compose.language", { language: "Deutsch" }, de)),
    ).toBeVisible();
    await page.getByTestId("compose-text").fill("Ein Beitrag auf Deutsch, mit Umlauten: äöüß.");
    await expectNoHorizontalOverflow(page, "composer");
    await page
      .getByTestId("compose")
      .getByRole("button", { name: text("compose.post", undefined, de), exact: true })
      .click();
    await expect(
      page.getByTestId("own-timeline").getByText("Ein Beitrag auf Deutsch, mit Umlauten: äöüß."),
    ).toBeVisible({ timeout: 20_000 });
    await expect(
      page.getByText(text("ownProfile.numbers", { followedBy: 0, follows: 0 }, de)),
    ).toBeVisible();
    await expectNoHorizontalOverflow(page, "profile with a post");
    await shoot(page, "profile with a post");

    await openTab(page, "tabs.explore", de);
    await expect(
      page.getByRole("heading", { name: text("search.title", undefined, de) }),
    ).toBeVisible();
    await expectNoHorizontalOverflow(page, "explore");
    await shoot(page, "explore");
    await openTab(page, "tabs.profile", de);
    await page.getByRole("link", { name: text("ownProfile.followersLink", undefined, de) }).click();
    await expect(
      page.getByRole("heading", { name: text("people.followersTitle", undefined, de) }),
    ).toBeVisible();
    await expect(page).toHaveTitle(text("people.followersTitle", undefined, de));
    await expectNoHorizontalOverflow(page, "followers");
    await shoot(page, "followers");
  });
});

test("a long right-to-left post shows in full and fits 360 wide", async ({ page, shoot }) => {
  await signedInAccount(page, { handle: uniqueHandle(), name: "ليلى نموذج من مدينة بعيدة جداً" });
  const sentence =
    "هذه جملة طويلة باللغة العربية تكتب من اليمين إلى اليسار، وفيها رقم ١٢٣ وكلمة Whitespace في وسطها. ";
  const body = sentence.repeat(8).trim();
  await openComposer(page);
  await page.getByTestId("compose-text").fill(body);
  await postButton(page).click();
  // A long post shows as an excerpt first, and in full on request.
  const timeline = page.getByTestId("own-timeline");
  const more = timeline.getByRole("button", { name: text("feed.readMore") });
  await expect(more).toBeVisible({ timeout: 20_000 });
  await expect(timeline.getByText(body, { exact: true })).toHaveCount(0);
  await expectNoHorizontalOverflow(page, "profile with a long right-to-left post");
  await shoot(page, "long right-to-left post");
  await more.click();
  await expect(timeline.getByRole("button", { name: text("feed.showLess") })).toBeVisible();
  await expect(timeline.getByText(body, { exact: true })).toBeVisible();
  await expectNoHorizontalOverflow(page, "profile with the post open");
  await shoot(page, "long right-to-left post open");
});
