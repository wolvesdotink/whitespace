// What the app asks the hub about money, and the one payment this device
// keeps the id of. No request here goes to the payment provider: the browser
// opens its pages.

import type { ApiClient, ApiFailure, components } from "@whitespace/api-client";
import { Platform } from "react-native";
import type { LegalText } from "../legal/useLegalText";
import type { ExportFile } from "../session/accountExport";
import type { Outcome } from "../session/controller";
import { type AccountValue, type DeviceValue, storedValue } from "../session/deviceValue";
import { mayHaveArrived, type Problem, problemOf } from "../session/problems";
import type { Page, PageReader } from "../state/pagedList";
import type { KeyValue } from "../stories/opened";

/** How far this account is with receiving money, as the hub says it. */
export type Receiving = {
  /** `not_begun`: no statement yet. `closed`: the hub takes no payments. */
  readonly state: components["schemas"]["AccountStatus"] | "not_begun" | "closed";
  /** Where the hub lets a person receive money, ISO 3166-1 alpha-2. */
  readonly countries: readonly string[];
  /** Whether everybody reads who supports this account, or `null` where the hub shows no such lists. */
  readonly supporters: boolean | null;
};

/** The terms of a payment made now, in euro cents and hundredths of a percent. */
export type Terms = {
  readonly minimum: number;
  /** The most an account can give in a day. */
  readonly maximum: number;
  readonly commission: number;
  /** Whether the hub lets somebody give the same amount each month. */
  readonly monthly: boolean;
  /** Whether everybody reads who supports the account and lets everybody know. */
  readonly supporters: boolean;
};

/** Who learns who gave. */
export type Visibility = components["schemas"]["Visibility"];

/** What a payment is. The hub takes a repeat only with all of it the same. */
export type Payment = {
  /** The id the app made, 32 lowercase hex digits. */
  readonly id: string;
  /** The account that gets it, or `null` if that is the platform itself. */
  readonly recipient: string | null;
  /** In euro cents. */
  readonly amount: number;
  readonly visibility: Visibility;
  /** Whether the same amount is given again each month until the person stops. */
  readonly monthly: boolean;
  /** The id of the recipient's open goal to count it for, if any. */
  readonly goal: string | null;
  /** The version of the terms the person agreed to, see `versionOf`. */
  readonly terms: string;
};

/** What the hub says of a payment this account gave, and of one it got. */
export type GivenPayment = components["schemas"]["SupportView"];
export type ReceivedPayment = components["schemas"]["SupportReceivedView"];

/** What goes from this account's money at the provider to its bank. */
export type Payouts = components["schemas"]["PayoutList"];
/** What moved in a calendar year of what this account got, in euro cents. */
export type ReceivedYear = components["schemas"]["ReceivedYear"];

/** What the hub says of a support this account gives each month. */
export type MonthlySupport = components["schemas"]["MonthlyView"];

/** What an account raises, as its owner reads it, and as everybody does. */
export type Raising = components["schemas"]["Raising"];
export type Raised = components["schemas"]["ShownRaising"];

/** An account that supports another, by its id. */
export type Supporter = { readonly id: string };

/** What this device does for a payment. */
type Device = {
  /** The version of a legal text, by which the hub knows what a person agreed to. */
  versionOf(text: LegalText): string;
  /** Hands the person a file, where the platform can. */
  readonly saveFile?: ((file: ExportFile) => Promise<unknown>) | undefined;
};

export interface MoneyApi extends Device {
  readReceiving(): Promise<Outcome<Receiving>>;
  /**
   * States what the form says, once, and answers the provider's page to open.
   * It works once and for a few minutes, so the app keeps it nowhere.
   */
  startReceiving(country: string): Promise<Outcome<string>>;
  /** A new page of the provider, for somebody who made the statement. */
  continueReceiving(): Promise<Outcome<string>>;
  readPayouts(): Promise<Outcome<Payouts>>;
  /**
   * The terms on which this account can support `account`, or the platform
   * itself for `null`. Answers `null` if it cannot. The phone app never offers
   * the platform: section 11 of decision 0006 says why.
   */
  readTerms(account: string | null): Promise<Outcome<Terms | null>>;
  /**
   * Asks for `payment` and answers the provider's page to pay it on, for a
   * repeat the same one. From here on it is the one under way.
   */
  pay(payment: Payment): Promise<Outcome<string>>;
  /**
   * What became of a payment, or `null` if the hub never got it, so that
   * nobody can have paid it. One that ended is under way no more.
   */
  readPayment(id: string): Promise<Outcome<GivenPayment | null>>;
  /** What this account gave, and what it got. */
  readonly readGiven: PageReader<GivenPayment>;
  readonly readReceived: PageReader<ReceivedPayment>;
  /** What came in each year, the newest first. Nothing before money came. */
  readYears(): Promise<Outcome<readonly ReceivedYear[]>>;
  /** What this account gives each month, also what ended. */
  readonly readMonthly: PageReader<MonthlySupport>;
  /** Stops a monthly support, and answers how it stands then. A repeat changes nothing. */
  stopMonthly(id: string): Promise<Outcome<MonthlySupport>>;
  /** The text the person agreed to for a monthly support, also when the hub serves another by now. */
  readAgreed(id: string): Promise<Outcome<LegalText>>;
  /** Agrees to the version `terms` for the months to come, and answers how the support stands then. */
  agreeMonthly(id: string, terms: string): Promise<Outcome<MonthlySupport>>;
  readRaising(): Promise<Outcome<Raising>>;
  /** Sets, changes or ends the own goal, and says what others see. A repeat changes nothing. */
  raise(wish: components["schemas"]["RaisingInput"]): Promise<Outcome<Raising>>;
  /** What everybody reads of what `account` raises, or `null` if that is nothing. Unsigned. */
  readRaised(account: string): Promise<Outcome<Raised | null>>;
  /** Who supports `account` and lets everybody know, by id. Nobody where the hub shows no list. Unsigned. */
  readSupporters(account: string, cursor: string | null): Promise<Outcome<Page<Supporter>>>;
  /** Lets everybody read who supports `account`, or nobody. A repeat changes nothing. */
  showSupporters(account: string, shown: boolean): Promise<Outcome<unknown>>;
  /** Takes this account off the list of who supports `account`. A repeat changes nothing. */
  leaveSupporters(account: string): Promise<Outcome<unknown>>;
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

type PaymentPage<T> = { payments: readonly T[]; next_cursor?: string | null };

/** A page of payments as the app's lists take it. */
function pageOfPayments<T>(
  answer: ApiFailure | { ok: true; data: PaymentPage<T> },
): Outcome<Page<T>> {
  if (!answer.ok) return failed(problemOf(answer.error, "payment"));
  const { payments, next_cursor = null } = answer.data;
  return { ok: true, value: { items: payments, nextCursor: next_cursor } };
}

/** Whether the hub says that there is nothing here for anybody to read. */
const showsNothing = ({ error }: ApiFailure) =>
  error.kind === "problem" && (error.is("nothing_shown") || error.is("payments_off"));

const answered = <T>(answer: ApiFailure | { ok: true; data: T }) =>
  answer.ok
    ? { ok: true as const, value: answer.data }
    : failed(problemOf(answer.error, "payment"));

const after = (cursor: string | null) => (cursor === null ? {} : { query: { cursor } });

export function moneyApi(hub: ApiClient, kept: AccountValue<string>, device: Device): MoneyApi {
  return {
    ...device,
    readReceiving: async () => {
      const answer = await hub.get("/payments/onboarding");
      if (answer.ok) {
        const { state, countries, supporters_shown: supporters = null } = answer.data;
        return { ok: true, value: { state: state ?? "not_begun", countries, supporters } };
      }
      const { error } = answer;
      return error.kind === "problem" && error.is("payments_off")
        ? { ok: true, value: { state: "closed", countries: [], supporters: null } }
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
    readPayouts: async () => {
      const answer = await hub.get("/payments/payouts");
      return answer.ok
        ? { ok: true, value: answer.data }
        : failed(problemOf(answer.error, "payment"));
    },
    readTerms: async (account) => {
      const off = (error: ApiFailure["error"]): Outcome<null> =>
        error.kind === "problem" && error.is("payments_off")
          ? { ok: true, value: null }
          : failed(problemOf(error, "payment"));
      if (account === null) {
        if (Platform.OS !== "web") return { ok: true, value: null };
        const answer = await hub.get("/payments/platform");
        if (!answer.ok) return off(answer.error);
        return {
          ok: true,
          value: { ...answer.data, commission: 0, monthly: false, supporters: false },
        };
      }
      const answer = await hub.get("/payments/recipients/{account}", { path: { account } });
      if (!answer.ok) return off(answer.error);
      const { can_receive, minimum, maximum, monthly } = answer.data;
      const { commission_basis_points: commission, supporters_shown: supporters } = answer.data;
      const terms = { minimum, maximum, commission, monthly, supporters };
      return { ok: true, value: can_receive ? terms : null };
    },
    pay: async ({ recipient, ...payment }) => {
      const earlier = kept.read();
      // Before the request: the tab can close at any time after it.
      kept.write(payment.id);
      const answer = await hub.post("/payments/support", {
        body: {
          ...payment,
          ...(recipient === null ? { platform: true } : { recipient }),
          adult: true,
          words: WORDS,
        },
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
      return { ok: true, value: answer.data };
    },
    readGiven: async (cursor) => pageOfPayments(await hub.get("/payments/support", after(cursor))),
    readReceived: async (cursor) =>
      pageOfPayments(await hub.get("/payments/received", after(cursor))),
    readYears: async () => {
      const answer = answered(await hub.get("/payments/received/years"));
      return answer.ok ? { ok: true, value: answer.value.years } : answer;
    },
    readMonthly: async (cursor) => {
      const answer = await hub.get("/payments/monthly", after(cursor));
      if (!answer.ok) return failed(problemOf(answer.error, "payment"));
      const { supports, next_cursor = null } = answer.data;
      return { ok: true, value: { items: supports, nextCursor: next_cursor } };
    },
    stopMonthly: async (id) =>
      answered(await hub.delete("/payments/monthly/{id}", { path: { id } })),
    readAgreed: async (id) =>
      answered(await hub.get("/payments/monthly/{id}/terms", { path: { id } })),
    agreeMonthly: async (id, terms) =>
      answered(await hub.put("/payments/monthly/{id}/terms", { path: { id }, body: { terms } })),
    readRaising: async () => answered(await hub.get("/payments/goal")),
    raise: async (wish) => {
      const answer = await hub.put("/payments/goal", { body: wish });
      if (answer.ok) return { ok: true, value: answer.data };
      const problem = problemOf(answer.error, "payment");
      // The words for this code are those for a giver.
      const unable = problem.kind === "payment" && problem.code === "cannot_receive";
      return failed(unable ? { kind: "payment", code: "no_goal" } : problem);
    },
    readRaised: async (account) => {
      const answer = await hub.get("/payments/goals/{account}", { path: { account } });
      return !answer.ok && showsNothing(answer) ? { ok: true, value: null } : answered(answer);
    },
    readSupporters: async (recipient, cursor) => {
      const answer = await hub.get("/payments/supporters/{recipient}", {
        path: { recipient },
        ...after(cursor),
      });
      if (!answer.ok) {
        return showsNothing(answer)
          ? { ok: true, value: { items: [], nextCursor: null } }
          : failed(problemOf(answer.error, "payment"));
      }
      const { accounts, next_cursor = null } = answer.data;
      return {
        ok: true,
        value: { items: accounts.map((id) => ({ id })), nextCursor: next_cursor },
      };
    },
    showSupporters: async (recipient, shown) =>
      answered(
        await hub.put("/payments/supporters/{recipient}", { path: { recipient }, body: { shown } }),
      ),
    leaveSupporters: async (recipient) =>
      answered(await hub.delete("/payments/supporters/{recipient}", { path: { recipient } })),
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
