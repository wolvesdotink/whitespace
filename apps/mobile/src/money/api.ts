// What the app asks the hub about money, and the one payment this device
// keeps the id of. No request here goes to the payment provider: the browser
// opens its pages.

import type { ApiClient, components } from "@whitespace/api-client";
import type { Outcome } from "../session/controller";
import { type AccountValue, type DeviceValue, storedValue } from "../session/deviceValue";
import { mayHaveArrived, type Problem, problemOf } from "../session/problems";
import type { KeyValue } from "../stories/opened";

/** How far this account is with receiving money, as the hub says it. */
export type Receiving = {
  /** `not_begun`: no statement yet. `closed`: the hub takes no payments. */
  readonly state: components["schemas"]["AccountStatus"] | "not_begun" | "closed";
  /** Where the hub lets a person receive money, ISO 3166-1 alpha-2. */
  readonly countries: readonly string[];
};

/** The terms of a payment made now, in euro cents and hundredths of a percent. */
export type Terms = {
  readonly minimum: number;
  /** The most an account can give in a day. */
  readonly maximum: number;
  readonly commission: number;
};

/** Who learns who gave. */
export type Visibility = components["schemas"]["Visibility"];

/** What a payment is. The hub takes a repeat only with all of it the same. */
export type Payment = {
  /** The id the app made, 32 lowercase hex digits. */
  readonly id: string;
  /** The account that gets it. */
  readonly recipient: string;
  /** In euro cents. */
  readonly amount: number;
  readonly visibility: Visibility;
};

/** What the hub says of a payment of this account. */
export type PaymentView = Omit<Payment, "id" | "recipient"> & {
  /** `null` once the account that got it is deleted. */
  readonly recipient: string | null;
  readonly state: components["schemas"]["SupportState"];
  /** Until when it can be paid, in seconds since the Unix epoch. */
  readonly until: number;
};

export interface MoneyApi {
  readReceiving(): Promise<Outcome<Receiving>>;
  /**
   * States what the form says, once, and answers the provider's page to open.
   * It works once and for a few minutes, so the app keeps it nowhere.
   */
  startReceiving(country: string): Promise<Outcome<string>>;
  /** A new page of the provider, for somebody who made the statement. */
  continueReceiving(): Promise<Outcome<string>>;
  /** The terms on which this account can support `account`, or `null` if it cannot. */
  readTerms(account: string): Promise<Outcome<Terms | null>>;
  /**
   * Asks for `payment` and answers the provider's page to pay it on, for a
   * repeat the same one. From here on it is the one under way.
   */
  pay(payment: Payment): Promise<Outcome<string>>;
  /**
   * What became of a payment, or `null` if the hub never got it, so that
   * nobody can have paid it. One that ended is under way no more.
   */
  readPayment(id: string): Promise<Outcome<PaymentView | null>>;
  /** The id of the payment made last on this device, until its end is known. */
  underWay(): string | null;
}

/** The version of the words the two forms show, which the payments README holds. */
const WORDS = 1;

/** Whether the hub says that nobody can pay the payment any more. */
export const isClosed = (problem: Problem) =>
  problem.kind === "payment" && problem.code === "support_closed";

const failed = (problem: Problem) => ({ ok: false, problem }) as const;

/** The page of an answer. The browser opens it, so another kind of address never passes. */
function pageOf(url: string): Outcome<string> {
  return /^https:\/\/[^\s@]+$/i.test(url)
    ? { ok: true, value: url }
    : failed({ kind: "unexpected" });
}

/** Whether the hub can hold a payment it answered with `problem`. */
const mayBeStored = (problem: Problem) =>
  mayHaveArrived(problem) ||
  (problem.kind === "payment" && ["provider_unavailable", "support_closed"].includes(problem.code));

export function moneyApi(hub: ApiClient, kept: AccountValue<string>): MoneyApi {
  return {
    readReceiving: async () => {
      const answer = await hub.get("/payments/onboarding");
      if (answer.ok) {
        const { state, countries } = answer.data;
        return { ok: true, value: { state: state ?? "not_begun", countries } };
      }
      const { error } = answer;
      return error.kind === "problem" && error.is("payments_off")
        ? { ok: true, value: { state: "closed", countries: [] } }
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
    readTerms: async (account) => {
      const answer = await hub.get("/payments/recipients/{account}", { path: { account } });
      if (!answer.ok) {
        const { error } = answer;
        return error.kind === "problem" && error.is("payments_off")
          ? { ok: true, value: null }
          : failed(problemOf(error, "payment"));
      }
      const { can_receive, minimum, maximum, commission_basis_points } = answer.data;
      const terms = { minimum, maximum, commission: commission_basis_points };
      return { ok: true, value: can_receive ? terms : null };
    },
    pay: async (payment) => {
      const earlier = kept.read();
      // Before the request: the tab can close at any time after it.
      kept.write(payment.id);
      const answer = await hub.post("/payments/support", {
        body: { ...payment, adult: true, words: WORDS },
      });
      if (answer.ok) return pageOf(answer.data.url);
      const problem = problemOf(answer.error, "payment");
      if (earlier !== payment.id && !mayBeStored(problem)) {
        if (earlier === null) kept.clear();
        else kept.write(earlier);
      }
      const noPage = problem.kind === "payment" && problem.code === "provider_unavailable";
      return failed(noPage ? { kind: "payment", code: "no_page" } : problem);
    },
    readPayment: async (id) => {
      const answer = await hub.get("/payments/support/{id}", { path: { id } });
      const ended = answer.ok
        ? answer.data.state !== "open"
        : answer.error.kind === "problem" && answer.error.is("payment_not_found");
      if (ended && kept.read() === id) kept.clear();
      if (!answer.ok) {
        return ended ? { ok: true, value: null } : failed(problemOf(answer.error, "payment"));
      }
      const { recipient = null, amount, visibility, state, expires_at } = answer.data;
      return { ok: true, value: { recipient, amount, visibility, state, until: expires_at } };
    },
    underWay: kept.read,
  };
}

/**
 * The payment under way in `storage`. Only its id: it tells nobody else who
 * uses the device who got what, since the hub answers the giver alone.
 */
export function storedPayment(storage: KeyValue | undefined): DeviceValue<string> {
  return storedValue(storage, "whitespace.payment", (value) =>
    typeof value === "string" ? value : null,
  );
}
