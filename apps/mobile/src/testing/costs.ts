// Answers of `GET /costs/months` for tests, as the hub writes them, and a
// fetch that serves them and records each request.

import type { components } from "@whitespace/api-client";

export type WireMonths = components["schemas"]["CostMonths"];
export type WireMonth = components["schemas"]["CostMonth"];

/**
 * November 2026 of the costs module README: three costs entered on
 * 1 December and the credit note that corrects the servers on 3 December,
 * with 1200 accounts at close.
 */
export function november(): WireMonth {
  return {
    month: "2026-11",
    total_cost_minor: "538240",
    categories: [
      { category: "infrastructure", amount_minor: "16240" },
      { category: "comment_review", amount_minor: "22000" },
      { category: "salaries", amount_minor: "500000" },
    ],
    entered: [
      {
        category: "infrastructure",
        kind: "cost",
        entered_on: "2026-12-01",
        amount_minor: "18240",
        entries: 1,
      },
      {
        category: "comment_review",
        kind: "cost",
        entered_on: "2026-12-01",
        amount_minor: "22000",
        entries: 1,
      },
      {
        category: "salaries",
        kind: "cost",
        entered_on: "2026-12-01",
        amount_minor: "500000",
        entries: 1,
      },
      {
        category: "infrastructure",
        kind: "correction",
        entered_on: "2026-12-03",
        amount_minor: "-2000",
        entries: 1,
      },
    ],
    last_entered_on: "2026-12-03",
    accounts_at_close: 1200,
    accounts_counted_on: "2026-12-01",
    cost_per_account_minor: "449",
  };
}

/** A month of one cost, entered on the first of the month after, which the hub did not close. */
export function plainMonth(month: string, amount: string): WireMonth {
  const [year = "2026", number = "01"] = month.split("-");
  const after =
    Number(number) === 12
      ? `${Number(year) + 1}-01`
      : `${year}-${String(Number(number) + 1).padStart(2, "0")}`;
  return {
    month,
    total_cost_minor: amount,
    categories: [{ category: "other", amount_minor: amount }],
    entered: [
      {
        category: "other",
        kind: "cost",
        entered_on: `${after}-01`,
        amount_minor: amount,
        entries: 2,
      },
    ],
    last_entered_on: `${after}-01`,
    accounts_at_close: null,
    accounts_counted_on: null,
    cost_per_account_minor: null,
  };
}

export function page(months: WireMonth[], next: string | null = null): WireMonths {
  return { currency: "EUR", currency_digits: 2, months, next_before: next };
}

export const EMPTY_LEDGER: WireMonths = {
  currency: null,
  currency_digits: null,
  months: [],
  next_before: null,
};

/** What an operator states beside the ledger, for the page of a hub. */
export const STATED = {
  hosting: { provider: "Example Hosting", energy_statement: "https://hosting.example/energy" },
  prices: { stored_gb_month: "0.044", served_gb: "0.1" },
  electricity: {
    servers_watts: { low: 5, high: 40 },
    stored_tb_month_watt_hours: { low: 1000, high: 10_000 },
  },
} as const satisfies Pick<WireMonths, "hosting" | "prices" | "electricity">;

/** One request as the fetch saw it. */
type SeenRequest = { url: string; init: RequestInit };

/**
 * A fetch that answers each request with `answer(url)`, a JSON body and a
 * status, or throws for a lost connection, and records every request.
 */
export function costFetch(
  answer: (
    url: URL,
  ) => { status: number; body: unknown; headers?: Record<string, string> } | "offline",
) {
  const seen: SeenRequest[] = [];
  const fetch = async (input: string, init: RequestInit): Promise<Response> => {
    seen.push({ url: input, init });
    const reply = answer(new URL(input));
    if (reply === "offline") throw new TypeError("Failed to fetch");
    const problem = reply.status >= 400;
    return new Response(JSON.stringify(reply.body), {
      status: reply.status,
      headers: {
        "Content-Type": problem ? "application/problem+json" : "application/json",
        ...reply.headers,
      },
    });
  };
  return { fetch, seen };
}
