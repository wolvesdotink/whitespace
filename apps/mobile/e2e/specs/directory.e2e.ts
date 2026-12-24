// Joining the people who are open to work together, finding the own entry
// among them, asking somebody, and leaving, in a build that offers requests.

import { loadCrypto } from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { expect, test } from "../fixtures";
import { newProfile, openApp, signedInAccount } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";

test.use({ collaborations: true });

test("a person reads their band, joins the directory, finds people by topic and leaves", async ({
  page,
  stack,
  shoot,
}) => {
  test.slow();
  const button = (name: string) => page.getByRole("button", { name, exact: true });
  const phone = page.viewportSize();
  const narrow = { width: 195, height: 422 };
  const inspect = async (name: string) => {
    await expectNoHorizontalOverflow(page, name);
    await shoot(page, name);
    await walkScreen(page, name);
    await expectAccessible(page, name);
  };
  /** At the phone's width, and at half of it, as with twice the zoom. */
  const inspectBoth = async (name: string) => {
    await inspect(name);
    await page.setViewportSize(narrow);
    await inspect(`${name}, narrow`);
    if (phone !== null) await page.setViewportSize(phone);
  };
  await signedInAccount(page, newProfile("Ada Author"));
  await openApp(page, "/working-together");
  await page
    .getByRole("link", { name: text("collaborations.directory.link"), exact: true })
    .click();
  await expect(page.getByTestId("directory-empty")).toBeVisible();
  await page.getByRole("link", { name: text("collaborations.directory.own"), exact: true }).click();
  await expect(page.getByTestId("entry-band")).toHaveText(
    text("collaborations.directory.band.under_1000"),
  );
  await expect(page.getByTestId("requests-from-now")).toBeVisible();
  await inspectBoth("the own entry before joining");
  await button(text("topic.film")).click();
  await button(text("collaborations.directory.work.both")).click();
  await button(text("collaborations.directory.entry.join")).click();
  await expect(page.getByTestId("entry-now")).toHaveText(
    text("collaborations.directory.entry.isIn"),
  );
  await inspect("the own entry");
  await button(text("common.back")).click();
  const person = (name: string) => page.getByTestId("directory-person").filter({ hasText: name });
  await expect(person("Ada Author")).toBeVisible();
  const crypto = await loadCrypto();
  const hub = { url: stack.hubUrl, rootKey: Buffer.from(stack.hubRootKey, "base64url") };
  for (const [name, from] of [
    ["Mira Meadow", "everyone"],
    ["Noor North", "verified_organisations"],
  ] as const) {
    const { client } = await imageAuthor(crypto, hub, newProfile(name));
    const entry = { topics: ["film" as const], languages: ["de"], work: "paid" as const };
    const joined = await client.put("/collaborations/directory/entry", { body: entry });
    const set = await client.put("/collaborations/requests-from", {
      body: { requests_from: from },
    });
    expect([joined.ok, set.ok]).toEqual([true, true]);
  }
  await button(text("collaborations.directory.change.topic")).click();
  await inspect("the choice of a topic");
  await button(text("topic.music")).click();
  await expect(page.getByTestId("directory-empty")).toBeVisible();
  await expect(button(text("collaborations.directory.change.topic"))).toBeFocused();
  await button(text("collaborations.directory.change.topic")).click();
  await button(text("topic.film")).click();
  await expect(person("Ada Author")).toContainText(text("collaborations.directory.looksFor.both"));
  const ask = page.getByRole("link", { name: text("collaborations.ask.open") });
  const notYou = page.getByText(text("collaborations.directory.notYou"), { exact: true });
  await expect(person("Mira Meadow").locator(ask)).toBeVisible();
  await expect(person("Noor North").locator(notYou)).toBeVisible();
  // One each: the own entry has neither.
  await expect(ask).toHaveCount(1);
  await expect(notYou).toHaveCount(1);
  await inspectBoth("the people open to work together");
  await ask.click();
  await expect(page.getByTestId("ask-title")).toBeVisible();
  await button(text("common.cancel")).click();
  await page.getByRole("link", { name: text("collaborations.directory.own"), exact: true }).click();
  await button(text("collaborations.directory.entry.leave")).click();
  await expect(page.getByTestId("entry-now")).toHaveText(
    text("collaborations.directory.entry.isOut"),
  );
  await button(text("common.back")).click();
  await expect(person("Mira Meadow")).toBeVisible();
  await expect(person("Ada Author")).toHaveCount(0);
});
