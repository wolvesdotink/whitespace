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
  /** Whether everybody reads who supports it, or `null` where the hub shows no such lists. */
  readonly supporters: boolean | null;
  /** Whether the hub is closed for support to organisations and this one can only pay. */
  readonly onlyPays?: boolean;
};

/** The terms of a payment made now, in euro cents and hundredths of a percent. */
export type Terms = {
  readonly minimum: number;
  /** The most an account can give in a day. */
  readonly maximum: number;
  readonly commission: number;
  /** Whether the hub lets somebody give the same amount each month. */
  readonly monthly: boolean;
  /** Whether everybody reads who supports it and lets everybody know. */
  readonly supporters: boolean;
};
/** How the money of a project is divided now, as a supporter reads it. */
export type Split = components["schemas"]["SupportSplit"];
/** The same for a project. `split` is `null` if its owner hides it. */
export type ProjectTerms = Terms & { readonly split: Split | null };
/** The same as the members of the project read it, also what nobody accepted yet. */
export type ProjectSplit = components["schemas"]["SplitView"];
/** What the owner of a project says its fund is for and was spent on. */
export type FundRecord = components["schemas"]["FundRecord"];
/** Who gets a payment: an account, a project whose members divide it, or the platform itself. */
export type Receiver =
  | { readonly recipient: string }
  | { readonly project: string }
  | { readonly platform: true };

/** Who learns who gave. */
export type Visibility = components["schemas"]["Visibility"];

/** What a payment is. The hub takes a repeat only with all of it the same. */
export type Payment = {
  /** The id the app made, 32 lowercase hex digits. */
  readonly id: string;
  readonly to: Receiver;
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
/** What it says of a payment for a part or a month. An older hub leaves out `work` and `given_back`. */
export type PartPayment = components["schemas"]["ListedPartPayment"];

/** What goes from this account's money at the provider to its bank. */
export type Payouts = components["schemas"]["PayoutList"];
/** What moved in a calendar year of what this account got, in euro cents. */
export type ReceivedYear = components["schemas"]["ReceivedYear"];

/** What the hub says of a support this account gives each month. */
export type MonthlySupport = components["schemas"]["MonthlyView"];

/** What somebody raises, as those read it whose money it is, and as everybody does. */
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

/** What this account, an organisation that it owns or a project collects money for, and how much came. */
export interface RaisingApi {
  /** To the cent, for those who read the money itself. */
  readRaising(): Promise<Outcome<Raising>>;
  /** Sets, changes or ends the goal, and says what others see. A repeat changes nothing. */
  raise(wish: components["schemas"]["RaisingInput"]): Promise<Outcome<Raising>>;
}

/** The money that one payee gets: this account, or an organisation that it owns. */
export interface ReceivingApi extends RaisingApi {
  readReceiving(): Promise<Outcome<Receiving>>;
  /**
   * States what the form says, once, and answers the provider's page to open.
   * It works once and for a few minutes, so the app keeps it nowhere.
   */
  startReceiving(country: string): Promise<Outcome<string>>;
  /** A new page of the provider, for somebody who made the statement. */
  continueReceiving(): Promise<Outcome<string>>;
  readPayouts(): Promise<Outcome<Payouts>>;
  readonly readReceived: PageReader<ReceivedPayment>;
  /** What came in each year, the newest first. Nothing before money came. */
  readYears(): Promise<Outcome<readonly ReceivedYear[]>>;
}

/** How the money of a project is divided, and what its fund is for. */
export interface SplitApi {
  /** What a project raises, for its members. Its owner alone changes it. */
  raisingOf(project: string): RaisingApi;
  readSplit(project: string): Promise<Outcome<ProjectSplit>>;
  /** Says what the project's fund is for, by its owner, in place of what `replaces` says. */
  sayPurpose(project: string, purpose: string, replaces: string): Promise<Outcome<FundRecord>>;
  /** Adds what the fund was spent on, under an id that the app drew. A repeat adds nothing. */
  addSpent(
    project: string,
    entry: string,
    spent: components["schemas"]["FundEntryInput"],
  ): Promise<Outcome<FundRecord>>;
  /** Takes the words of an entry away. Its day and its amount stay. */
  takeSpentBack(project: string, entry: string): Promise<Outcome<FundRecord>>;
  /** Sets who gets which part from now on, by the project's owner. A repeat changes nothing. */
  declareSplit(
    project: string,
    wish: components["schemas"]["SplitInput"],
  ): Promise<Outcome<ProjectSplit>>;
  /** Accepts the own share as it was read. A repeat changes nothing. */
  acceptShare(
    project: string,
    read: components["schemas"]["AcceptInput"],
  ): Promise<Outcome<ProjectSplit>>;
}

export interface MoneyApi extends Device, ReceivingApi, SplitApi {
  /** The same for an organisation. The hub answers its owners and nobody else. */
  receivingOf(organisation: string): ReceivingApi;
  splitOf(organisation: string): SplitApi;
  /**
   * The terms on which this account can support `account`, or the platform
   * itself for `null`. Answers `null` if it cannot. The phone app never offers
   * the platform: section 11 of decision 0006 says why.
   */
  readTerms(account: string | null): Promise<Outcome<Terms | null>>;
  readProjectTerms(project: string): Promise<Outcome<ProjectTerms | null>>;
  /**
   * Asks for `payment` and answers the provider's page to pay it on, for a
   * repeat the same one. From here on it is the one under way.
   */
  pay(payment: Payment): Promise<Outcome<string>>;
  /**
   * Asks for the provider's page on which `organisation` pays for the part at
   * `index` of the version of the terms that this device showed. Every owner
   * gets the same page at each repeat, so nobody pays twice.
   */
  payPart(organisation: string, part: components["schemas"]["PartInput"]): Promise<Outcome<string>>;
  /** What an organisation paid for agreed work, the newest first. The hub answers its owners and nobody else. */
  paidBy(organisation: string): PageReader<PartPayment>;
  /**
   * What became of a payment, or `null` if the hub never got it, so that
   * nobody can have paid it. One that ended is under way no more.
   */
  readPayment(id: string): Promise<Outcome<GivenPayment | null>>;
  /** What a project got, for its members, each with the reader's own part. */
  receivedBy(project: string): PageReader<ReceivedPayment>;
  /** What this account gave. */
  readonly readGiven: PageReader<GivenPayment>;
  /** What this account gives each month, also what ended. */
  readonly readMonthly: PageReader<MonthlySupport>;
  /** Stops a monthly support, and answers how it stands then. A repeat changes nothing. */
  stopMonthly(id: string): Promise<Outcome<MonthlySupport>>;
  /** The text the person agreed to for a monthly support, also when the hub serves another by now. */
  readAgreed(id: string): Promise<Outcome<LegalText>>;
  /** Agrees to the version `terms` for the months to come, and answers how the support stands then. */
  agreeMonthly(id: string, terms: string): Promise<Outcome<MonthlySupport>>;
  /** What everybody reads of what `of`, an account or a project, raises, or `null` if that is nothing. Unsigned. */
  readRaised(of: string): Promise<Outcome<Raised | null>>;
  /** Who supports `of`, an account or a project, and lets everybody know, by id. Nobody where the hub shows no list. Unsigned. */
  readSupporters(of: string, cursor: string | null): Promise<Outcome<Page<Supporter>>>;
  /** Lets everybody read who supports `of`, which this account is or owns, or nobody. A repeat changes nothing. */
  showSupporters(of: string, shown: boolean): Promise<Outcome<unknown>>;
  /** Takes this account off the list of who supports `of`. A repeat changes nothing. */
  leaveSupporters(of: string): Promise<Outcome<unknown>>;
  /** The id of the payment made last on this device, until its end is known. */
  underWay(): string | null;
}

/** The version of the words the two forms show, which the payments README holds. */
const WORDS = 1;

/** Whether the hub says that nobody can pay the payment any more. */
export const isClosed = (problem: Problem) =>
  problem.kind === "payment" && problem.code === "support_closed";

const NOBODY = { ok: true, value: null } as const;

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

/** The projects module answers what its owner says of a fund. */
const said = <T>(answer: ApiFailure | { ok: true; data: T }) =>
  answer.ok
    ? { ok: true as const, value: answer.data }
    : failed(problemOf(answer.error, "project"));

/** What a hub that takes no payments says about terms: nobody can support anybody. */
const noTerms = ({ error }: ApiFailure): Outcome<null> =>
  error.kind === "problem" && error.is("payments_off")
    ? NOBODY
    : failed(problemOf(error, "payment"));

/** The terms in an answer about somebody or a project, or `null` if nobody can support them. */
function termsOf(
  answer: ApiFailure | { ok: true; data: components["schemas"]["RecipientView"] },
): Outcome<Terms | null> {
  if (!answer.ok) return noTerms(answer);
  const { can_receive, minimum, maximum, monthly } = answer.data;
  const { commission_basis_points: commission, supporters_shown: supporters } = answer.data;
  const terms = { minimum, maximum, commission, monthly, supporters };
  return { ok: true, value: can_receive ? terms : null };
}

/** What a hub answers about the goal and the total behind the two requests. */
function raisingApi(
  read: () => Promise<ApiFailure | { ok: true; data: Raising }>,
  set: (
    body: components["schemas"]["RaisingInput"],
  ) => Promise<ApiFailure | { ok: true; data: Raising }>,
): RaisingApi {
  return {
    readRaising: async () => answered(await read()),
    raise: async (wish) => {
      const answer = answered(await set(wish));
      const { problem } = answer.ok ? { problem: null } : answer;
      // The words for this code are those for a giver.
      return problem?.kind === "payment" && problem.code === "cannot_receive"
        ? failed({ kind: "payment", code: "no_goal" })
        : answer;
    },
  };
}

const after = (cursor: string | null) => (cursor === null ? {} : { query: { cursor } });

/** What `organisation` gets, or without one the account that signs. */
function receivingApi(hub: ApiClient, organisation?: string): ReceivingApi {
  const query = organisation === undefined ? {} : { organisation };
  return {
    ...raisingApi(
      () => hub.get("/payments/goal", { query }),
      (body) => hub.put("/payments/goal", { query, body }),
    ),
    readReceiving: async () => {
      const answer = await hub.get("/payments/onboarding", { query });
      if (answer.ok) {
        const { state, countries, supporters_shown: supporters = null } = answer.data;
        // An older hub does not say it, and is open for support then.
        const onlyPays = answer.data.takes_support === false;
        return {
          ok: true,
          value: { state: state ?? "not_begun", countries, supporters, onlyPays },
        };
      }
      const { error } = answer;
      return error.kind === "problem" && error.is("payments_off")
        ? { ok: true, value: { state: "closed", countries: [], supporters: null } }
        : failed(problemOf(error, "payment"));
    },
    startReceiving: async (country) => {
      const answer = await hub.post("/payments/onboarding", {
        query,
        body: {
          adult: true,
          legal_notice_read: true,
          words: WORDS,
          country,
          ...(organisation !== undefined && { may_act: true }),
        },
      });
      if (answer.ok) return pageOf(answer.data.url);
      const problem = problemOf(answer.error, "payment");
      // The words for this code are those for a giver.
      const closed = problem.kind === "payment" && problem.code === "cannot_receive";
      return failed(closed ? { kind: "payment", code: "page_not_public" } : problem);
    },
    continueReceiving: async () => {
      const answer = await hub.post("/payments/onboarding/link", { query });
      return answer.ok ? pageOf(answer.data.url) : failed(problemOf(answer.error, "payment"));
    },
    readPayouts: async () => answered(await hub.get("/payments/payouts", { query })),
    readReceived: async (cursor) => {
      const page = cursor === null ? query : { ...query, cursor };
      return pageOfPayments(await hub.get("/payments/received", { query: page }));
    },
    readYears: async () => {
      const answer = answered(await hub.get("/payments/received/years", { query }));
      return answer.ok ? { ok: true, value: answer.value.years } : answer;
    },
  };
}

/** The split and the fund of projects for `organisation`, or without one for the account that signs. */
function splitApi(hub: ApiClient, organisation?: string): SplitApi {
  const query = organisation === undefined ? {} : { organisation };
  return {
    raisingOf: (id) =>
      raisingApi(
        () => hub.get("/payments/projects/{id}/goal", { path: { id }, query }),
        (body) => hub.put("/payments/projects/{id}/goal", { path: { id }, query, body }),
      ),
    readSplit: async (id) =>
      answered(await hub.get("/payments/projects/{id}/split", { path: { id }, query })),
    declareSplit: async (id, body) =>
      answered(await hub.put("/payments/projects/{id}/split", { path: { id }, query, body })),
    sayPurpose: async (id, purpose, replaces) =>
      said(
        await hub.put("/projects/{id}/fund", { path: { id }, query, body: { purpose, replaces } }),
      ),
    addSpent: async (id, entry, body) => {
      const path = { path: { id, entry }, query, body };
      const answer = await hub.put("/projects/{id}/fund/entries/{entry}", path);
      // The app sends no entry that the hub cannot read, but its clock can be fast.
      const isAhead = !answer.ok && answer.error.kind === "problem" && answer.error.is("malformed");
      return isAhead ? failed({ kind: "project", code: "day_ahead" }) : said(answer);
    },
    takeSpentBack: async (id, entry) =>
      said(await hub.delete("/projects/{id}/fund/entries/{entry}", { path: { id, entry }, query })),
    acceptShare: async (id, body) => {
      const path = { path: { id }, query, body };
      const answer = answered(await hub.post("/payments/projects/{id}/split/acceptance", path));
      const { problem } = answer.ok ? { problem: null } : answer;
      // The words of a giver would be wrong here.
      return problem?.kind === "payment" && problem.code === "cannot_receive"
        ? failed({ kind: "payment", code: "receive_first" })
        : answer;
    },
  };
}

export function moneyApi(hub: ApiClient, kept: AccountValue<string>, device: Device): MoneyApi {
  return {
    ...device,
    ...receivingApi(hub),
    receivingOf: (organisation) => receivingApi(hub, organisation),
    ...splitApi(hub),
    splitOf: (organisation) => splitApi(hub, organisation),
    readTerms: async (account) => {
      if (account !== null) {
        return termsOf(await hub.get("/payments/recipients/{account}", { path: { account } }));
      }
      if (Platform.OS !== "web") return NOBODY;
      const answer = await hub.get("/payments/platform");
      if (!answer.ok) return noTerms(answer);
      return {
        ok: true,
        // An older hub does not say it, and takes one gift at a time.
        value: {
          ...answer.data,
          monthly: answer.data.monthly === true,
          commission: 0,
          supporters: false,
        },
      };
    },
    readProjectTerms: async (id) => {
      const answer = await hub.get("/payments/projects/{id}/terms", { path: { id } });
      const terms = termsOf(answer);
      if (!terms.ok || terms.value === null) return terms.ok ? NOBODY : terms;
      const split = answer.ok ? (answer.data.split ?? null) : null;
      return { ok: true, value: { ...terms.value, split } };
    },
    receivedBy: (id) => async (cursor) =>
      pageOfPayments(
        await hub.get("/payments/projects/{id}/received", { path: { id }, ...after(cursor) }),
      ),
    pay: async ({ to, ...payment }) => {
      const earlier = kept.read();
      // Before the request: the tab can close at any time after it.
      kept.write(payment.id);
      const answer = await hub.post("/payments/support", {
        body: { ...payment, ...to, adult: true, words: WORDS },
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
    payPart: async (organisation, body) => {
      const answer = await hub.post("/payments/parts", { query: { organisation }, body });
      if (answer.ok) return pageOf(answer.data.url);
      const problem = problemOf(answer.error, "payment");
      if (problem.kind !== "payment") return failed(problem);
      // The words for these two codes are those of a support.
      if (problem.code === "cannot_receive")
        return failed({ kind: "payment", code: "part_closed" });
      const noPage = problem.code === "provider_unavailable";
      return failed(noPage ? { kind: "payment", code: "no_page" } : problem);
    },
    paidBy: (organisation) => async (cursor) => {
      for (let from = cursor; ; ) {
        const query = { organisation, ...(from !== null && { cursor: from }) };
        const page = pageOfPayments(await hub.get("/payments/parts", { query }));
        if (!page.ok) return page;
        // The hub also lists what the organisation delivers, and pages that nobody paid on.
        const items = page.value.items.filter(({ pays, paid_at }) => pays && paid_at != null);
        from = page.value.nextCursor;
        if (items.length > 0 || from === null)
          return { ok: true, value: { items, nextCursor: from } };
      }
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
    readRaised: async (recipient) => {
      const answer = await hub.get("/payments/goals/{recipient}", { path: { recipient } });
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
