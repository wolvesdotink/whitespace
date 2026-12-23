// What the app asks the hub about money. No request here goes to the payment
// provider: the browser opens its pages.

import type { ApiClient, components } from "@whitespace/api-client";
import type { Outcome } from "../session/controller";
import { type Problem, problemOf } from "../session/problems";

/**
 * How far this account is with receiving money, as the hub says it.
 * `not_begun`: no statement yet. `closed`: the hub takes no payments.
 */
export type Receiving = components["schemas"]["AccountStatus"] | "not_begun" | "closed";

export interface MoneyApi {
  readReceiving(): Promise<Outcome<Receiving>>;
  /**
   * States what the form says, once, and answers the provider's page to open.
   * It works once and for a few minutes, so the app keeps it nowhere.
   */
  startReceiving(country: string): Promise<Outcome<string>>;
  /** A new page of the provider, for somebody who made the statement. */
  continueReceiving(): Promise<Outcome<string>>;
}

/** The version of the words the form shows, which the payments README holds. */
const WORDS = 1;

const failed = (problem: Problem) => ({ ok: false, problem }) as const;

/** The page of an answer. The browser opens it, so another kind of address never passes. */
function pageOf(url: string): Outcome<string> {
  return /^https:\/\/[^\s@]+$/i.test(url)
    ? { ok: true, value: url }
    : failed({ kind: "unexpected" });
}

export function moneyApi(hub: ApiClient): MoneyApi {
  return {
    readReceiving: async () => {
      const answer = await hub.get("/payments/onboarding");
      if (answer.ok) return { ok: true, value: answer.data.state ?? "not_begun" };
      const { error } = answer;
      return error.kind === "problem" && error.is("payments_off")
        ? { ok: true, value: "closed" }
        : failed(problemOf(error, "payment"));
    },
    startReceiving: async (country) => {
      const answer = await hub.post("/payments/onboarding", {
        body: { adult: true, legal_notice_read: true, words: WORDS, country },
      });
      return answer.ok ? pageOf(answer.data.url) : failed(problemOf(answer.error, "payment"));
    },
    continueReceiving: async () => {
      const answer = await hub.post("/payments/onboarding/link");
      return answer.ok ? pageOf(answer.data.url) : failed(problemOf(answer.error, "payment"));
    },
  };
}
