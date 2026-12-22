// The public cost page of a hub that takes payments, whose database holds what
// it stored of them: four months and the rate that follows from the first three.

import { expect, test } from "../fixtures";
import { openApp } from "../support/app";
import { expectAccessible, expectNoHorizontalOverflow } from "../support/checks";
import { text } from "../support/messages";
import { showScheme } from "../support/scheme";

const MONTHS = ["2025-07", "2025-08", "2025-09", "2025-10"];

/** Rows of `costs.month_payments`, where null waits, and of `costs.rates`. */
const STORED = `{
  "months": [
    {"month": "2025-07-01", "volume": 10000000, "commission": 1000000, "support": null, "borne": 2300},
    {"month": "2025-08-01", "volume": 10000000, "commission": 1000000, "support": 60000, "borne": 2300},
    {"month": "2025-09-01", "volume": 20000000, "commission": 2000000, "support": 30000, "borne": 2300},
    {"month": "2025-10-01", "volume": 1200000, "commission": 55320, "support": null, "borne": 2300}
  ],
  "rates": [
    {"quarter": "2025-07-01", "set_on": "2025-10-15", "rate": 461, "ceiling": 1000,
     "reserve_months": 6, "costs": 1500000, "late_costs": 0, "borne": 6900, "commission": 4000000,
     "support": 90000, "volume": 40000000, "reserve_before": 0, "founders": 0, "reserve": 2583100,
     "reserve_target": 3013800, "needed": 1847600, "ledger_total": 1500000}
  ]
}`;

test.use({
  hubEnv: {
    WS_TEST_HUB_COSTS: MONTHS.map((month) =>
      JSON.stringify({ id: month, month, category: "other", amount: "5000.00", currency: "EUR" }),
    ).join("\n"),
    WS_TEST_HUB_COST_PAYMENTS: STORED,
  },
});

test("anyone reads what came in, what waits and how the rate follows @desktop", async ({
  page,
  shoot,
}) => {
  await openApp(page, "/platform-costs");
  const rate = page.getByTestId("cost-commission");
  await expect(rate.getByRole("heading", { level: 2, name: "Commission: 4.61%" })).toBeVisible();
  await expect(rate.getByText("€18,476.00")).toBeVisible();
  await expect(rate.getByText(/on January 15, 2026 at the earliest/)).toBeVisible();

  const october = page.getByTestId("cost-month-2025-10");
  await expect(october.getByText(text("costs.waiting"))).toBeVisible();
  await expect(october.getByText(/€4,469\.80 is missing/)).toBeVisible();

  await expectNoHorizontalOverflow(page, "costs with payments");
  await shoot(page, "costs with payments");
  for (const scheme of ["light", "dark"] as const) {
    await showScheme(page, scheme);
    await expectAccessible(page, `costs with payments (${scheme})`);
  }
});
