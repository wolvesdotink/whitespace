// What a moderator told the police about a case, as the note beside it holds
// it: what they typed, the body for the hub and what its answer means.

import type { ApiError, components } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { type Sent, sentWith } from "./decision";
import { timeIn } from "./order";

export type CrimeReport = components["schemas"]["CrimeReport"];

/** What a moderator told the police about a case, as the hub keeps it. */
export type CrimeReportView = components["schemas"]["CrimeReportView"];

/** `notes` with `note`, which the hub answers again when somebody noted the same before. */
export const withNote = (
  notes: readonly CrimeReportView[],
  note: CrimeReportView,
): CrimeReportView[] => [...notes.filter(({ report }) => !same(report, note.report)), note];

const same = (one: CrimeReport, other: CrimeReport): boolean =>
  one.authority === other.authority &&
  (one.reference ?? null) === (other.reference ?? null) &&
  one.reported_at === other.reported_at &&
  one.sent === other.sent;

const FIELDS = [
  ["authority", "/authority", "orders.error.line"],
  ["reference", "/reference", "danger.error.reference"],
  ["reported", "/reported_at", "orders.error.received"],
  ["sent", "/sent", "orders.error.text"],
] as const satisfies readonly (readonly [string, string, AdminMessageId])[];

export type Field = (typeof FIELDS)[number][0];

/** What the moderator typed, the time as `YYYY-MM-DD HH:MM` on this device's clock. */
export type Draft = Readonly<Record<Field, string>>;

/** The sentence at `field` if it is one of the `wrong` ones. */
export function errorAt(field: Field, wrong: readonly Field[]): AdminMessageId | undefined {
  return wrong.includes(field) ? FIELDS.find(([name]) => name === field)?.[2] : undefined;
}

/** The body for `draft`, or the fields that stop it, in the form's order. */
export function bodyOf(draft: Draft): CrimeReport | readonly Field[] {
  const reported_at = timeIn(draft.reported);
  const wrong = FIELDS.flatMap(([field]) => {
    if (field === "reported") return reported_at === null ? [field] : [];
    return field !== "reference" && draft[field].trim() === "" ? [field] : [];
  });
  if (reported_at === null || wrong.length > 0) return wrong;
  return {
    authority: draft.authority.trim(),
    reference: draft.reference.trim() || null,
    reported_at,
    sent: draft.sent.trim(),
  };
}

/** What the hub's answer to a note means. */
export function sentOf(error: ApiError): Sent<Field> {
  return sentWith(error, (problem) => {
    if (!problem.is("invalid_report")) return null;
    const { pointer } = problem.read();
    const field = FIELDS.find(([, at]) => at === pointer);
    return field === undefined ? null : { kind: "field", field: field[0] };
  });
}

/** The categories in which somebody's life or safety can depend on the report, as strings: a newer hub can send others. */
const DANGER: readonly string[] = ["violence_or_threat", "self_harm", "child_sexual_abuse"];

/** Whether what to do in danger stands open on the case `view` from the start. */
export const inDanger = ({
  reports,
  known_images,
}: {
  readonly reports: readonly { readonly category: string }[];
  readonly known_images?: readonly unknown[] | null;
}): boolean =>
  reports.some(({ category }) => DANGER.includes(category)) || (known_images ?? []).length > 0;
