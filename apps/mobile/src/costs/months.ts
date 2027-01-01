// The platform's costs per finished month, as the hub serves them at
// `GET /costs/months` (costs module README, "The platform's costs"). The
// answer is checked once, here, and turned into values the screen shows as
// they are: the cost page adds, rounds and estimates nothing of its own. The
// footprint screen estimates from the prices in the same answer.

import { type components, createApiClient, type FetchFunction } from "@whitespace/api-client";
import type { MessageId } from "@whitespace/i18n";
import type { Outcome } from "../session/controller";
import { problemOf } from "../session/problems";

type Wire = components["schemas"]["CostMonths"];

/** What a cost was for, in the order the hub lists them. */
export type Category = components["schemas"]["Category"];

/** Whether an entry is a cost, or a correction of a cost entered before. */
export type EntryKind = components["schemas"]["EntryKind"];

/**
 * Every category the app reads, with the message that names it: the one
 * list of categories. A category the API gains fails the type check here,
 * and the parser accepts it once it has a name.
 */
export const CATEGORY_NAMES = {
  infrastructure: "costs.category.infrastructure",
  comment_review: "costs.category.commentReview",
  payment_fees: "costs.category.paymentFees",
  app_store_fees: "costs.category.appStoreFees",
  salaries: "costs.category.salaries",
  other: "costs.category.other",
} as const satisfies Record<Category, MessageId>;

/** Every kind of entry the app reads, with the message that names it. */
export const KIND_NAMES = {
  cost: "costs.kindCost",
  correction: "costs.kindCorrection",
} as const satisfies Record<EntryKind, MessageId>;

function isCategory(value: unknown): value is Category {
  return typeof value === "string" && Object.hasOwn(CATEGORY_NAMES, value);
}

function isKind(value: unknown): value is EntryKind {
  return typeof value === "string" && Object.hasOwn(KIND_NAMES, value);
}

/**
 * An amount of the ledger: whole minor units of `currency`, with `digits`
 * digits after the point. A sum can pass 2^53, so it stays a `bigint` and
 * never becomes a `number`.
 */
export type Money = {
  readonly minor: bigint;
  readonly currency: string;
  readonly digits: number;
};

/** A month of the calendar, as the hub writes it: `YYYY-MM`, in UTC. */
export type CalendarMonth = { readonly year: number; readonly month: number };

/** A day of the calendar, as the hub writes it: `YYYY-MM-DD`, in UTC. */
export type CalendarDay = CalendarMonth & { readonly day: number };

/** The entries of one category and kind entered on one day, summed by the hub. */
export type Entered = {
  readonly category: Category;
  /** `correction` for entries that change a cost entered before. */
  readonly kind: EntryKind;
  readonly on: CalendarDay;
  readonly amount: Money;
  /** How many ledger entries the hub summed into `amount`. */
  readonly entries: number;
};

/**
 * The payments of a finished month. An amount is null while it waits for a
 * later month, because it could show what one person gave or got.
 */
export type MonthPayments = {
  readonly commission: Money | null;
  /** Support given to the platform. */
  readonly support: Money | null;
  /** The fees and losses the platform bore itself. */
  readonly borne: Money | null;
  /** What came in less what was spent, without the amounts that wait. */
  readonly difference: Money;
};

/** The commission rate in force. Rates are hundredths of a percent. */
export type Commission = {
  readonly rate: number;
  readonly ceiling: number;
  /** How many months of costs the reserve is to hold. */
  readonly reserveMonths: number;
  /**
   * The first month the next rate comes from and the day it applies from, the
   * earliest possible while `rate` is null. Null before the first calculation.
   */
  readonly next: {
    readonly quarter: CalendarMonth;
    readonly from: CalendarDay;
    readonly rate: number | null;
  } | null;
  /** What produced the rate, or null for the ceiling it starts at. */
  readonly calculation: Calculation | null;
};

/** The numbers of one quarter that produced a rate, as the hub calculated them. */
export type Calculation = {
  readonly quarter: CalendarMonth;
  /** The day since when the rate applies. */
  readonly since: CalendarDay;
  readonly costs: Money;
  readonly borne: Money;
  /** The part of what the reserve lacks that this rate asks for, or below zero what it holds beyond its target. */
  readonly topUp: Money;
  readonly support: Money;
  /** The costs, `borne` and `topUp` less the support: what the commission has to bring. */
  readonly needed: Money;
  readonly volume: Money;
  readonly reserve: Money;
  readonly reserveTarget: Money;
  readonly founders: Money;
  readonly lateCosts: Money;
};

/**
 * One finished month. Every number is one the hub served, the cost per
 * account included: the hub divides once, from the exact sum.
 */
export type CostMonth = {
  /** The month as the hub wrote it, `YYYY-MM`: the list's key and the `before` of a page. */
  readonly id: string;
  readonly month: CalendarMonth;
  /** What the month cost, corrections included. */
  readonly cost: Money;
  /** Each category with at least one entry, in the hub's order. */
  readonly categories: readonly { readonly category: Category; readonly amount: Money }[];
  /** Oldest day first, then costs before corrections, as the hub orders them. */
  readonly entered: readonly Entered[];
  readonly lastEnteredOn: CalendarDay;
  /**
   * The accounts the hub held when it closed the month, the day it counted
   * them, and the cost per account, which is null when there were none.
   * `nodeShare` is the share of them with a computer of their own connected,
   * in hundredths of a percent, or null where the hub does not say it. Null
   * when the hub did not close the month.
   */
  readonly accounts: {
    readonly atClose: number;
    readonly countedOn: CalendarDay;
    readonly perAccount: Money | null;
    readonly nodeShare: number | null;
  } | null;
  /** Null when the hub did not take payments by then. */
  readonly payments: MonthPayments | null;
};

/** Where the platform runs, as its operator states it. */
export type Hosting = {
  readonly provider: string;
  /** The https address where the provider itself says which energy it uses. */
  readonly energyStatement: string;
};

/** What the operator says a unit costs the platform. A price can have more digits than the currency. */
export type UnitPrices = {
  /** For keeping 10^9 bytes for 30 days. */
  readonly storedGbMonth: Money;
  /** For serving 10^9 bytes. */
  readonly servedGb: Money;
  /** The minor digits of the currency, for an amount made from the prices. */
  readonly digits: number;
};

/** The least and the most that an amount can be, where nobody measures it. */
export type Range = { readonly low: number; readonly high: number };

/** How much electricity the operator says the platform takes. */
export type Electricity = {
  /** What all rented servers take at any moment, with disks, backups and cooling. */
  readonly serversWatts: Range;
  /** What keeping 10^12 bytes for 30 days takes, with every copy and the cooling. */
  readonly storedTbMonthWattHours: Range;
};

/** What the operator states beside the ledger, the same on every page. Null where it states nothing. */
export type Stated = {
  readonly hosting: Hosting | null;
  readonly prices: UnitPrices | null;
  readonly electricity: Electricity | null;
};

/** One page of months, newest first. */
export type CostPage = Stated & {
  /**
   * `empty` while the ledger holds no entry at all, as the hub says by a
   * null currency. `open` once it holds one, also when no month with an
   * entry is over yet.
   */
  readonly ledger: "empty" | "open";
  readonly months: readonly CostMonth[];
  /** The month to pass as `before` for the next page, or null after the last. */
  readonly next: string | null;
  /** Null on a hub that takes no payments. */
  readonly commission: Commission | null;
};

/**
 * Reads one page: the newest months with `before` null, else the months
 * before it. `fresh` asks the hub itself, past any copy a cache keeps.
 */
export type CostReader = (before: string | null, fresh?: boolean) => Promise<Outcome<CostPage>>;

/**
 * The reader of the hub's public costs. It sends `GET /costs/months`
 * without a signer, so the API client sends no signature and no cookie:
 * the request is the same for every reader, signed in or not, and names
 * none. The hub lets caches keep an answer for an hour; a fresh read goes
 * past them, and the hub's limit per client bounds how often.
 */
export function costReader(baseUrl: string, fetch: FetchFunction): CostReader {
  const cached = createApiClient({ baseUrl, fetch });
  const fresh = createApiClient({
    baseUrl,
    fetch: (input, init) => fetch(input, { ...init, cache: "no-cache" }),
  });
  return async (before, past = false) => {
    const answer = await (past ? fresh : cached).get("/costs/months", {
      ...(before !== null && { query: { before } }),
    });
    // A body that is no JSON, such as a proxy's error page, fails in the
    // client and reads as a problem of Whitespace.
    if (!answer.ok) return { ok: false, problem: problemOf(answer.error) };
    return readCostPage(answer.data, before);
  };
}

/**
 * A page of the hub's JSON, read with `before` as its `before`, or the
 * problem `costs_unreadable` when this version of the app cannot read it:
 * another try gets the same answer.
 */
export function readCostPage(wire: Wire, before: string | null): Outcome<CostPage> {
  const page = parseCostPage(wire, before);
  return page === null
    ? { ok: false, problem: { kind: "costs_unreadable" } }
    : { ok: true, value: page };
}

const AMOUNT = /^-?(?:0|[1-9][0-9]*)$/;
const MONTH = /^([0-9]{4})-(0[1-9]|1[0-2])$/;
const DAY = /^([0-9]{4})-(0[1-9]|1[0-2])-(0[1-9]|[12][0-9]|3[01])$/;
/** A price as the hub writes it: below 1,000 units, with at most `PRICE_DIGITS` digits after the point. */
const PRICE = /^(0|[1-9][0-9]{0,2})(?:\.([0-9]{1,6}))?$/;
export const PRICE_DIGITS = 6;
const CURRENCY = /^[A-Z]{3}$/;
/**
 * ISO 4217 gives a currency 0 to 4 minor digits (the hub's four currencies
 * have 2). A value outside is not a currency the formatter can show.
 */
const MAX_DIGITS = 4;

/**
 * Checks the hub's answer to a read with `before` and turns it into a page,
 * or null when any part of it is not what the API describes: the screen
 * then says that this version cannot read it, rather than show a number it
 * cannot trust. The months fall strictly and lie before `before`, and
 * `next_before` is the page's last month, as the hub pages them, so pages
 * read one after the other never repeat a month.
 */
export function parseCostPage(wire: Wire, before: string | null = null): CostPage | null {
  // The types describe the API; the checks hold for any JSON.
  if (!isObject(wire) || !Array.isArray(wire.months)) return null;
  const currency = wire.currency ?? null;
  const digits = wire.currency_digits ?? null;
  const next = wire.next_before ?? null;
  if (next !== null && monthOf(next) === null) return null;
  // A hub from before the operator's statements leaves the fields out.
  const runs = wire.hosting ?? null;
  const hosting = runs === null ? null : parseHosting(runs);
  if (runs !== null && hosting === null) return null;
  const takes = wire.electricity ?? null;
  const electricity = takes === null ? null : parseElectricity(takes);
  if (takes !== null && electricity === null) return null;
  if (currency === null || digits === null) {
    // An empty ledger has no currency, and so no month and no next page.
    if (currency !== null || digits !== null || wire.months.length > 0 || next !== null) {
      return null;
    }
    const none = { months: [], next: null, commission: null, prices: null };
    return { ledger: "empty", ...none, hosting, electricity };
  }
  if (!CURRENCY.test(currency) || !Number.isInteger(digits) || digits < 0 || digits > MAX_DIGITS) {
    return null;
  }
  // A number in JSON was already read as a double, which rounds above 2^53.
  const money: Read = (text) =>
    typeof text === "string" && AMOUNT.test(text)
      ? { minor: BigInt(text), currency, digits }
      : null;
  const bound = before === null ? null : monthOf(before);
  if (before !== null && bound === null) return null;
  let above = bound === null ? Number.POSITIVE_INFINITY : monthIndex(bound);
  const months: CostMonth[] = [];
  for (const month of wire.months) {
    const parsed = isObject(month) ? parseMonth(month, money) : null;
    if (parsed === null || monthIndex(parsed.month) >= above) return null;
    above = monthIndex(parsed.month);
    months.push(parsed);
  }
  if (next !== null && next !== months.at(-1)?.id) return null;
  // A hub from before the payments leaves the field out.
  const rate = wire.commission ?? null;
  const commission = rate === null ? null : parseCommission(rate, money);
  if (rate !== null && commission === null) return null;
  const units = wire.prices ?? null;
  const prices = units === null ? null : parsePrices(units, currency, digits);
  if (units !== null && prices === null) return null;
  return { ledger: "open", months, next, commission, hosting, prices, electricity };
}

function parseHosting(wire: NonNullable<Wire["hosting"]>): Hosting | null {
  const { provider, energy_statement: energyStatement } = wire;
  if (typeof provider !== "string" || provider === "") return null;
  // The page links to it: no other scheme may run on a press.
  if (typeof energyStatement !== "string" || !energyStatement.startsWith("https://")) return null;
  return { provider, energyStatement };
}

function parseElectricity(wire: NonNullable<Wire["electricity"]>): Electricity | null {
  const range = (raw: typeof wire.servers_watts): Range | null => {
    if (!isObject(raw)) return null;
    const { low, high } = raw;
    if (!Number.isSafeInteger(low) || !Number.isSafeInteger(high)) return null;
    return low > 0 && low <= high ? { low, high } : null;
  };
  const serversWatts = range(wire.servers_watts);
  const storedTbMonthWattHours = range(wire.stored_tb_month_watt_hours);
  return serversWatts && storedTbMonthWattHours && { serversWatts, storedTbMonthWattHours };
}

function parsePrices(
  wire: NonNullable<Wire["prices"]>,
  currency: string,
  digits: number,
): UnitPrices | null {
  const price = (text: unknown): Money | null => {
    const match = typeof text === "string" ? PRICE.exec(text) : null;
    if (match === null) return null;
    const [, whole = "", fraction = ""] = match;
    const shown = fraction.padEnd(digits, "0");
    return { minor: BigInt(whole + shown), currency, digits: shown.length };
  };
  const storedGbMonth = price(wire.stored_gb_month);
  const servedGb = price(wire.served_gb);
  return storedGbMonth && servedGb && { storedGbMonth, servedGb, digits };
}

type Read = (text: string) => Money | null;

/** What `read` makes of the amounts it reads, or null when one is unreadable. */
function readAll<T>(money: Read, read: (amount: (text: string) => Money) => T): T | null {
  let readable = true;
  const value = read((text) => {
    const amount = money(text);
    if (amount === null) readable = false;
    return amount ?? { minor: 0n, currency: "", digits: 0 };
  });
  return readable ? value : null;
}

function parseCommission(wire: NonNullable<Wire["commission"]>, money: Read): Commission | null {
  const rate = wire.rate_basis_points;
  const ceiling = wire.ceiling_basis_points;
  const reserveMonths = wire.reserve_months;
  if (![rate, ceiling, reserveMonths].every((n) => Number.isInteger(n) && n >= 0)) return null;
  const after = wire.next ?? null;
  const next = after === null ? null : parseNext(after);
  if (after !== null && next === null) return null;
  const force = { rate, ceiling, reserveMonths, next };
  const numbers = wire.calculation ?? null;
  if (numbers === null) return { ...force, calculation: null };
  const quarter = monthOf(numbers.quarter);
  const since = dayOf(numbers.since);
  if (quarter === null || since === null) return null;
  const calculation = readAll(money, (amount) => ({
    quarter,
    since,
    costs: amount(numbers.costs_minor),
    borne: amount(numbers.borne_minor),
    topUp: amount(numbers.reserve_top_up_minor),
    support: amount(numbers.support_minor),
    needed: amount(numbers.needed_minor),
    volume: amount(numbers.volume_minor),
    reserve: amount(numbers.reserve_minor),
    reserveTarget: amount(numbers.reserve_target_minor),
    founders: amount(numbers.founders_minor),
    lateCosts: amount(numbers.late_costs_minor),
  }));
  return calculation && { ...force, calculation };
}

function parseNext(wire: components["schemas"]["NextRate"]): Commission["next"] {
  const quarter = monthOf(wire.quarter);
  const from = dayOf(wire.from);
  const rate = wire.rate_basis_points ?? null;
  if (
    quarter === null ||
    from === null ||
    (rate !== null && !(Number.isInteger(rate) && rate >= 0))
  )
    return null;
  return { quarter, from, rate };
}

function parsePayments(
  wire: NonNullable<Wire["months"][number]["payments"]>,
  money: Read,
): MonthPayments | null {
  return readAll(money, (amount) => {
    const waiting = (text: string | null = null) => (text === null ? null : amount(text));
    return {
      commission: waiting(wire.commission_minor),
      support: waiting(wire.support_minor),
      borne: waiting(wire.borne_minor),
      difference: amount(wire.difference_minor),
    };
  });
}

function parseMonth(wire: Wire["months"][number], money: Read): CostMonth | null {
  const month = monthOf(wire.month);
  const cost = money(wire.total_cost_minor);
  const lastEnteredOn = dayOf(wire.last_entered_on);
  if (month === null || cost === null || lastEnteredOn === null) return null;
  if (!Array.isArray(wire.categories) || !Array.isArray(wire.entered)) return null;
  const categories: { category: Category; amount: Money }[] = [];
  for (const row of wire.categories) {
    if (!isObject(row)) return null;
    const amount = money(row.amount_minor);
    if (amount === null || !isCategory(row.category)) return null;
    categories.push({ category: row.category, amount });
  }
  const entered: Entered[] = [];
  for (const row of wire.entered) {
    if (!isObject(row)) return null;
    const amount = money(row.amount_minor);
    const on = dayOf(row.entered_on);
    if (amount === null || on === null || !isCategory(row.category)) return null;
    if (!isKind(row.kind)) return null;
    if (!Number.isSafeInteger(row.entries) || row.entries < 1) return null;
    entered.push({ category: row.category, kind: row.kind, on, amount, entries: row.entries });
  }
  const atClose = wire.accounts_at_close ?? null;
  const countedOn = wire.accounts_counted_on ?? null;
  const perAccount = wire.cost_per_account_minor ?? null;
  let accounts: CostMonth["accounts"] = null;
  if (atClose !== null || countedOn !== null) {
    const counted = countedOn === null ? null : dayOf(countedOn);
    if (atClose === null || counted === null) return null;
    if (!Number.isSafeInteger(atClose) || atClose < 0) return null;
    const per = perAccount === null ? null : money(perAccount);
    if (perAccount !== null && per === null) return null;
    // The hub serves a cost per account exactly when there were accounts.
    if ((per === null) !== (atClose === 0)) return null;
    // A hub from before the share leaves the field out.
    const nodeShare = wire.node_share_basis_points ?? null;
    if (nodeShare !== null && !(Number.isInteger(nodeShare) && nodeShare >= 0)) return null;
    accounts = { atClose, countedOn: counted, perAccount: per, nodeShare };
  } else if (perAccount !== null) {
    return null;
  }
  const paid = wire.payments ?? null;
  const payments = paid === null ? null : parsePayments(paid, money);
  if (paid !== null && payments === null) return null;
  return { id: wire.month, month, cost, categories, entered, lastEnteredOn, accounts, payments };
}

function isObject(value: unknown): boolean {
  return typeof value === "object" && value !== null && !Array.isArray(value);
}

/** A month's place in a count of months: the month after has the next number. */
export function monthIndex({ year, month }: CalendarMonth): number {
  return year * 12 + month - 1;
}

/** The month at a place that `monthIndex` gave. */
export function monthAt(index: number): CalendarMonth {
  return { year: Math.floor(index / 12), month: (index % 12) + 1 };
}

/** `YYYY-MM` as a calendar month, or null. */
function monthOf(text: string): CalendarMonth | null {
  const match = MONTH.exec(text);
  if (match === null) return null;
  return { year: Number(match[1]), month: Number(match[2]) };
}

/** `YYYY-MM-DD` as a calendar day that exists, or null. */
export function dayOf(text: string): CalendarDay | null {
  const match = DAY.exec(text);
  if (match === null) return null;
  const year = Number(match[1]);
  const month = Number(match[2]);
  const day = Number(match[3]);
  // 31 February passes the pattern; the calendar refuses it.
  if (utcDate({ year, month, day }).getUTCMonth() !== month - 1) return null;
  return { year, month, day };
}

/**
 * Midnight UTC of a calendar day. `Date.UTC` reads the years 0 to 99 as
 * 1900 to 1999, and the ledger accepts months back to 0001-01.
 */
export function utcDate({ year, month, day = 1 }: CalendarMonth & { day?: number }): Date {
  const date = new Date(0);
  date.setUTCFullYear(year, month - 1, day);
  return date;
}
