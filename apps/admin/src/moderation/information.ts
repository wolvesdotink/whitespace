// An order of an authority for information about a person, as an owner enters
// it from the authority's mail. The form never asks about whom: the hub shows
// nothing of an account here, and an owner writes the data on the server.

import type { ApiError, components } from "@whitespace/api-client";
import type { StaffClient } from "@whitespace/crypto";
import { ADMIN_MESSAGES, type AdminMessageId, type Locale } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import { type Refusal, refusalOf } from "../staff/refusal";
import { type Sent, sentWith } from "./decision";
import { timeIn } from "./order";
import { plain } from "./words";

export type InformationOrderView = components["schemas"]["InformationOrderView"];
export type NewInformationOrder = components["schemas"]["NewInformationOrder"];

/** Each field of the form in its order, the hub's pointer to it, and the sentence that stands there. */
const FIELDS = [
  ["authority", "/order/authority", "orders.error.line"],
  ["country", "/order/country", "orders.error.country"],
  ["reference", "/order/reference", "orders.error.line"],
  ["legalBasis", "/order/legal_basis", "orders.error.line"],
  ["received", "/order/received_at", "orders.error.received"],
  ["deadline", "/order/deadline_at", "orders.error.deadline"],
  ["redress", "/order/redress", "orders.error.text"],
  ["silentUntil", "/silent_until", "orders.error.silence"],
] as const satisfies readonly (readonly [string, string, AdminMessageId])[];

export type Field = (typeof FIELDS)[number][0];

/** What the owner typed, the times as `YYYY-MM-DD HH:MM` on this device's clock. */
export type Draft = Readonly<Record<Field, string>>;

export const EMPTY_DRAFT: Draft = {
  authority: "",
  country: "",
  reference: "",
  legalBasis: "",
  received: "",
  deadline: "",
  redress: "",
  silentUntil: "",
};

/** The sentence at `field` if it is one of the `wrong` ones. */
export function errorAt(field: Field, wrong: readonly Field[]): AdminMessageId | undefined {
  return wrong.includes(field) ? FIELDS.find(([name]) => name === field)?.[2] : undefined;
}

/** The body for `draft`, or the fields that stop it, in the form's order. */
export function bodyOf(draft: Draft): NewInformationOrder | readonly Field[] {
  const received_at = timeIn(draft.received);
  const deadline_at = timeIn(draft.deadline);
  const silent_until = timeIn(draft.silentUntil);
  const holds: Readonly<Record<Field, boolean>> = {
    authority: draft.authority.trim() !== "",
    country: /^[a-z]{2}$/i.test(draft.country.trim()),
    reference: draft.reference.trim() !== "",
    legalBasis: draft.legalBasis.trim() !== "",
    received: received_at !== null,
    deadline: deadline_at !== null || draft.deadline.trim() === "",
    redress: draft.redress.trim() !== "",
    silentUntil: silent_until !== null || draft.silentUntil.trim() === "",
  };
  const wrong = FIELDS.flatMap(([field]) => (holds[field] ? [] : [field]));
  if (received_at === null || wrong.length > 0) return wrong;
  return {
    order: {
      authority: draft.authority.trim(),
      country: draft.country.trim().toUpperCase(),
      reference: draft.reference.trim(),
      legal_basis: draft.legalBasis.trim(),
      received_at,
      deadline_at,
      redress: draft.redress.trim(),
    },
    silent_until,
  };
}

/** What the hub's answer to an entry means. */
export function sentOf(error: ApiError): Sent<Field> {
  return sentWith(error, (problem) => {
    if (problem.is("order_entered")) {
      return { kind: "refused", refusal: "orders.entered_before", certain: true };
    }
    if (!problem.is("invalid_order")) return null;
    const { pointer } = problem.read();
    const field = FIELDS.find(([, at]) => at === pointer);
    return field === undefined ? null : { kind: "field", field: field[0] };
  });
}

/** What the hub's refusal to tell the person means: the silence, or that nothing went out. */
export function tellSentOf(error: ApiError): Sent<never> {
  return sentWith(error, (problem) => {
    if (problem.is("order_silent")) {
      return { kind: "refused", refusal: "information.still_silent", certain: true };
    }
    return problem.is("nobody_to_tell")
      ? { kind: "refused", refusal: "information.nobody", certain: true }
      : null;
  });
}

/**
 * What is left to do about the order `view` at the time `now`: to `answer` it,
 * to `wait` until the authority lets us speak, or to `tell` the people whose
 * data went out. `done` when nothing is.
 */
export function leftToDo(
  view: InformationOrderView,
  now: number,
): "answer" | "wait" | "tell" | "done" {
  if (view.not_an_order || view.told_at != null) return "done";
  if (view.answered_at == null) return "answer";
  if (!view.given.some(({ account }) => account != null)) return "done";
  return (view.silent_until ?? 0) > now ? "wait" : "tell";
}

/**
 * Whether `me` can say that no authority ordered this: only another owner than
 * who entered it, also after an answer, and not once data went out for it.
 */
export const canBeNone = (view: InformationOrderView, me: string): boolean =>
  !view.not_an_order && view.staff !== me && view.given.length === 0;

/** What the hub's refusal means that no authority ordered this. */
export function noneSentOf(error: ApiError): Sent<never> {
  return sentWith(error, (problem) =>
    problem.is("invalid_order")
      ? { kind: "refused", refusal: "information.not_none", certain: true }
      : null,
  );
}

/** The order `id` as the hub has it now, or why it could not be read. */
export async function readOrder(
  client: Pick<StaffClient, "informationOrders">,
  id: string,
  signal: AbortSignal,
): Promise<InformationOrderView | Refusal> {
  let cursor: string | undefined;
  do {
    const answer = await client.informationOrders(cursor, signal);
    if (!answer.ok) return refusalOf(answer.error);
    const found = answer.data.orders.find(({ order_id }) => order_id === id);
    if (found !== undefined) return found;
    cursor = answer.data.next_cursor ?? undefined;
  } while (cursor !== undefined);
  return "refusal.other";
}

/** Whether the answer written from `shown` is still the one for `now`. */
export const sameAnswer = (shown: InformationOrderView, now: InformationOrderView): boolean =>
  answerIn("en", shown) === answerIn("en", now);

/** The command that writes what the order `view` asks for, with `owner` as who runs it. */
export const commandOf = (view: InformationOrderView, owner: string): string =>
  `ws-api --export-account ACCOUNT --order ${view.order_id} --records NAMES --by ${owner} --to FILE`;

/** The answer to the order `view` in `locale`, for the owner's mail. */
export function answerIn(locale: Locale, view: InformationOrderView): string {
  const intl = createIntl({ locale, messages: ADMIN_MESSAGES[locale] });
  const { authority, country, reference, received_at } = view.order;
  return intl.formatMessage(
    { id: "information.answer" },
    {
      authority: plain(authority),
      country,
      reference: plain(reference),
      id: view.order_id,
      // The mail goes to another place, so the time names its zone.
      received: intl.formatDate(received_at * 1000, {
        ...({ year: "numeric", month: "long", day: "numeric" } as const),
        ...({ hour: "2-digit", minute: "2-digit", timeZoneName: "short" } as const),
      }),
      given: view.given.length === 0 ? "no" : "yes",
    },
  );
}
