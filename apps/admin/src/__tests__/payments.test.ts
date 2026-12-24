// What the Payments section says about a payment and what it sends.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { ApiProblem } from "@whitespace/api-client";
import { ADMIN_MESSAGES, type AdminMessageId } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import openapi from "../../../../api/openapi.json";
import {
  actionLabel,
  inputOf,
  type PaymentView,
  paymentIdIn,
  questionOf,
  reasonText,
  rowsOf,
  sentOf,
  supporterText,
  wordsFor,
} from "../payments/words";

const intl = createIntl({ locale: "en", messages: ADMIN_MESSAGES.en });
const README = readFileSync(
  join(__dirname, "../../../../crates/modules/payments/README.md"),
  "utf8",
);
const ID = "0f".repeat(16);

const VIEW: PaymentView = {
  amount: 1050,
  currency: "EUR",
  opened_at: 1_790_000_000,
  supporter: "paid",
  refund_owed: 990,
  suspended: false,
  to_project: false,
  recipient_deleted: false,
  transfer: "held",
  reasons: ["refund_owed"],
  possible: [...openapi.components.schemas.PaymentAction.enum] as PaymentView["possible"],
  actions: [],
};

test("every reason code of the payments README has a sentence, and another one shows as sent", () => {
  const section = README.split("## What staff do")[1]?.split("`GET /payments/cases/{id}`")[0] ?? "";
  const rows = section.split("\n").filter((line) => line.startsWith("| `"));
  const codes = [
    ...rows.flatMap((row) => [...(row.split("|")[1] ?? "").matchAll(/`(\w+)`/g)]),
    ...section.matchAll(/\(`(\w+)`\)/g),
  ].map((match) => match[1] ?? "");
  expect(codes).toEqual(expect.arrayContaining(["refund_owed", "won_nothing", "waits_for_payee"]));
  const unknown = codes.filter((code) => reasonText(intl, code).includes(code));
  expect(unknown).toEqual([]);
  expect(reasonText(intl, "of_a_newer_hub")).toContain("of_a_newer_hub");
});

test("every action has a label and a question with its amount: what is owed for a settled refund", () => {
  for (const action of VIEW.possible) {
    expect(actionLabel(action)).not.toBeNull();
    const amount = action === "settle_refund" ? "€9.90" : "€10.50";
    expect(questionOf(intl, VIEW, action)).toContain(amount);
  }
  const deleted = { ...VIEW, recipient_deleted: true };
  expect(questionOf(intl, deleted, "send_transfer")).toContain("They deleted their account here");
  expect(questionOf(intl, VIEW, "send_transfer")).not.toContain("deleted");
  const suspended = { ...VIEW, suspended: true };
  expect(questionOf(intl, suspended, "send_transfer")).toContain("nothing is sent until");
  expect(questionOf(intl, VIEW, "send_transfer")).not.toContain("until");
});

test("the words about holding money back name the project of a payment to one", () => {
  const holds = ["suspend_transfers", "resume_transfers"] as const;
  for (const locale of ["en", "de"] as const) {
    const intl = createIntl({ locale, messages: ADMIN_MESSAGES[locale] });
    const said = (to_project: boolean) => {
      const view = { ...VIEW, to_project };
      const say = (id: AdminMessageId) => intl.formatMessage({ id }, wordsFor(view));
      return holds
        .flatMap((act) => [
          questionOf(intl, view, act),
          say(`payments.do.${act}`),
          say(`payments.does.${act}`),
        ])
        .concat(say("payments.suspended"));
    };
    expect(said(true).filter((text) => !/project|Projekt/.test(text))).toEqual([]);
    expect(said(false).filter((text) => /project|Projekt/.test(text))).toEqual([]);
  }
});

test("staff read what the supporter reads, and nothing before the money is there", () => {
  const said = (supporter: NonNullable<PaymentView["supporter"]> | null) =>
    supporterText(intl, { ...VIEW, supporter });
  expect(said("disputed")).toBe(ADMIN_MESSAGES.en["payments.supporter.disputed"]);
  expect(said("given_back")).toBe(ADMIN_MESSAGES.en["payments.supporter.given_back"]);
  expect(said("partly_given_back")).toBe(ADMIN_MESSAGES.en["payments.supporter.partly_given_back"]);
  expect(said(null)).toBeNull();
});

test("a note that staff pay a refund themselves never reads as money that went back", () => {
  const note = {
    staff: ID,
    action: "settle_refund",
    reason: "By bank transfer",
    at: 43_200,
  } as const;
  const said = (supporter: "paid" | "given_back") =>
    supporterText(intl, { ...VIEW, supporter, actions: [note] });
  expect(said("paid")).toMatch(
    /^Staff noted on Jan 1, 1970.* cannot see whether the money arrived/,
  );
  // The bank gave it back after all.
  expect(said("given_back")).toBe(ADMIN_MESSAGES.en["payments.supporter.given_back"]);
});

test("a payment with two reasons is one row, where it first stood", () => {
  const cases = [
    { payment: "a", reason: "refund_failed" },
    { payment: "b", reason: "transfer_refused" },
    { payment: "a", reason: "refund_owed" },
  ];
  expect(rowsOf(cases)).toEqual([
    { payment: "a", reasons: ["refund_failed", "refund_owed"] },
    { payment: "b", reasons: ["transfer_refused"] },
  ]);
});

test("a payment id is read as the provider and the log show it", () => {
  const hyphens = "0F0F0F0F-0f0f-0f0f-0f0f-0f0f0f0f0f0f";
  expect([ID, ` ${hyphens} `, `${ID}0`, "tr_123"].map(paymentIdIn)).toEqual([ID, ID, null, null]);
});

test("two actions carry two ids, and one that is not possible any more was not done", () => {
  const [one, two] = [inputOf("refund", "Double payment"), inputOf("refund", "Double payment")];
  expect(one).toEqual({
    id: expect.stringMatching(/^[0-9a-f]{32}$/),
    action: "refund",
    reason: "Double payment",
  });
  expect(two.id).not.toBe(one.id);
  const late = {
    type: "about:blank",
    title: null,
    detail: null,
    instance: null,
    pointer: null,
    block: null,
    objects: null,
    code: "action_not_possible",
  };
  expect(sentOf(new ApiProblem(409, late, {}, new Headers()))).toEqual({ kind: "first" });
});
