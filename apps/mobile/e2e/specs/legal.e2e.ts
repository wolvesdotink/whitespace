// The operator's legal texts and the words before an account is made, with
// the texts of support/legal-texts on the shared hub.

import { expect, test } from "../fixtures";
import { createAccount, expectWelcome, openApp } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

test("a stranger reads the terms, then signs up past the words about age and terms @desktop", async ({
  page,
  shoot,
}) => {
  const sent = recordHubRequests(page);
  await openApp(page, "/legal-texts/terms");
  await expect(page.getByRole("heading", { name: "How moderation works", level: 2 })).toBeVisible();
  await expect(page).toHaveTitle(text("legal.terms"));
  const write = page.getByRole("link", { name: "write to us" });
  await expect(write).toHaveAttribute("href", "mailto:help@example.org");
  await write.click();
  // No empty tab is left beside the mail program.
  expect(page.context().pages()).toHaveLength(1);
  expect(sent).toEqual([{ method: "GET", path: "/legal/terms/en", signed: false }]);
  await expectNoHorizontalOverflow(page, "terms");
  await shoot(page, "terms");
  await walkScreen(page, "terms");
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `terms (${scheme})`);
  }

  await page.getByRole("button", { name: text("common.back") }).click();
  await expectWelcome(page);
  await expect(page.getByText("You must be at least 16 years old.")).toBeVisible();
  await page.getByRole("link", { name: "privacy statement", exact: true }).click();
  await expect(page).toHaveURL("/legal-texts/privacy");
  await expect(page.getByText("The hub keeps what a test writes")).toBeVisible();
  await page.goBack();
  await createAccount(page);
});
