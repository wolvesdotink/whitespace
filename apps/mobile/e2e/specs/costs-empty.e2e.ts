// The public cost page against the shared hub, whose ledger holds nothing:
// it says that no costs were entered yet, not that the read failed.

import { expect, test } from "../fixtures";
import { openApp } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { recordHubRequests } from "../support/hub";
import { walkScreen } from "../support/keyboard";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

test("an empty ledger reads as no costs entered yet @desktop", async ({ page, shoot }) => {
  const sent = recordHubRequests(page);
  await openApp(page, "/platform-costs");
  await expect(page.getByRole("heading", { name: text("costs.title"), level: 1 })).toBeVisible();
  await expect(page.getByText(text("costs.emptyTitle"))).toBeVisible();
  await expect(page.getByText(text("costs.emptyBody"))).toBeVisible();
  await expect(page.getByRole("button", { name: text("common.tryAgain") })).toHaveCount(0);
  await expectNoHorizontalOverflow(page, "costs, empty");
  await shoot(page, "costs, empty");
  await walkScreen(page, "costs, empty");
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `costs, empty (${scheme})`);
  }
  expect(sent.filter(({ path }) => path.startsWith("/costs/"))).toEqual([
    { method: "GET", path: "/costs/months", signed: false },
  ]);
});
