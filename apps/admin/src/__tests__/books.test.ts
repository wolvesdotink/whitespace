// The tables that an accountant gets of a month.

import { ADMIN_MESSAGES } from "@whitespace/i18n/admin";
import { csvOf } from "@whitespace/ui";
import { createIntl } from "react-intl";
import { type Books, rowsOf, type Table } from "../payments/books";

// Jest has no asset registry for the typeface and the drawings, which say nothing here.
jest.mock("react-native-svg", () => ({}));
jest.mock("expo-font", () => ({ useFonts: () => [true], isLoaded: () => true }));

const BOOKS: Books = {
  accounts: [
    {
      account: "payable",
      opening: -84_500,
      moved: [
        { kind: "charge", debit: 0, credit: 100_000 },
        { kind: "transfer", debit: 184_505, credit: 0 },
      ],
      closing: 5,
    },
  ],
  commission: [
    { country: "FR", kept: 20_050, given_back: 30_000 },
    { country: null, kept: 100, given_back: 0 },
  ],
};

const linesOf = (locale: "en" | "de", table: Table) => {
  const intl = createIntl({ locale, messages: ADMIN_MESSAGES[locale] });
  const bytes = csvOf(locale, rowsOf(intl, "2025-03", BOOKS, table));
  return new TextDecoder().decode(bytes).split("\r\n");
};

it("puts each balance of an account on its side, with what moved between the two", () => {
  expect(linesOf("en", "accounts").slice(0, 5)).toEqual([
    '"Month","Account","Entries","Debit","Credit","Currency"',
    '"2025-03","Owed to recipients","Opening balance","0.00","845.00","EUR"',
    '"2025-03","Owed to recipients","Payments","0.00","1000.00","EUR"',
    '"2025-03","Owed to recipients","Transfers to recipients","1845.05","0.00","EUR"',
    '"2025-03","Owed to recipients","Closing balance","0.05","0.00","EUR"',
  ]);
});

it("adds up the commission of the countries and names projects apart", () => {
  const { de } = ADMIN_MESSAGES;
  expect(linesOf("de", "commission").slice(1, 4)).toEqual([
    '"2025-03";"FR";"200,50";"300,00";"-99,50";"EUR"',
    `"2025-03";"${de["payments.books.projects"]}";"1,00";"0,00";"1,00";"EUR"`,
    '"2025-03";"Alle";"201,50";"300,00";"-98,50";"EUR"',
  ]);
});
