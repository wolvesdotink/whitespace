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
  await expect(page.getByRole("link", { name: "write to us" })).toHaveAttribute(
    "href",
    "mailto:help@example.org",
  );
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

test("an invitation link fills in its code, also after a reload, and no request before the account names it @desktop", async ({
  page,
  shoot,
}) => {
  const code = "10AB-CDEF-GH23";
  const urls: string[] = [];
  page.on("request", (request) => urls.push(request.url()));
  await page.route("**/identity/sign-up", (route) =>
    route.fulfill({ json: { sign_up: "invited" } }),
  );
  await openApp(page, `/invitation#${code}`);
  const field = page.getByLabel(text("welcome.invitation"));
  await expect(field).toHaveValue(code);
  await page.reload();
  await expect(field).toHaveValue(code);
  expect(urls.filter((url) => url.split("#")[0]?.includes(code))).toEqual([]);
  await shoot(page, "invitation");
  await walkScreen(page, "invitation");
  await expectAccessible(page, "invitation");
});
