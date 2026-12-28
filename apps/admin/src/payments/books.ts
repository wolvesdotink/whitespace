// The tables of a month that an accountant gets.

import type { components } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";

export type Books = components["schemas"]["MonthBooks"];
export const TABLES = ["accounts", "commission"] as const;
export type Table = (typeof TABLES)[number];
type Row = (string | number)[];

/** The rows of a table of `month`, `YYYY-MM`. A number is an amount in cents. */
export function rowsOf(intl: IntlShape, month: string, books: Books, table: Table): Row[] {
  const say = (id: AdminMessageId) => intl.formatMessage({ id });
  const { head, body } =
    table === "accounts" ? accounts(say, books.accounts) : commission(say, books.commission);
  return [
    [say("payments.books.month"), ...head, say("payments.books.currency")],
    ...body.map((row) => [month, ...row, "EUR"]),
    [],
    [say("payments.books.counts")],
  ];
}

type Say = (id: AdminMessageId) => string;

/** Each balance stands on its side, so no amount is below zero and both columns of a kind of row add up to the same. */
function accounts(say: Say, all: Books["accounts"]) {
  const balance = (words: AdminMessageId, sum: number) => [
    say(words),
    Math.max(sum, 0),
    Math.max(-sum, 0),
  ];
  return {
    head: [
      say("payments.books.account"),
      say("payments.books.entry"),
      say("payments.books.debit"),
      say("payments.books.credit"),
    ],
    body: all.flatMap(({ account, opening, moved, closing }) =>
      [
        balance("payments.books.opening", opening),
        ...moved.map((of) => [say(`payments.books.entry.${of.kind}`), of.debit, of.credit]),
        balance("payments.books.closing", closing),
      ].map((row) => [say(`payments.books.account.${account}`), ...row]),
    ),
  };
}

function commission(say: Say, all: Books["commission"]) {
  const row = (name: string, of: Books["commission"]) => {
    const kept = of.reduce((sum, country) => sum + country.kept, 0);
    const back = of.reduce((sum, country) => sum + country.given_back, 0);
    return [name, kept, back, kept - back];
  };
  return {
    head: [
      say("payments.books.country"),
      say("payments.books.kept"),
      say("payments.books.given_back"),
      say("payments.books.rest"),
    ],
    body: [
      ...all.map((of) => row(of.country ?? say("payments.books.projects"), [of])),
      row(say("payments.books.sum"), all),
    ],
  };
}
