// An order of an authority as the form builds it from the authority's mail,
// what its links name, the question before it is sent, and what the hub's
// answer means. The hub's rules own what an order may hold: the app checks
// what it has to read itself, the times and the links, and that nothing
// required is blank.

import type { ApiError, components } from "@whitespace/api-client";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { type Format, type Rule, type Sent, sentWith } from "./decision";
import { type ContentRef, kindOf, type OrderView } from "./words";

export type NewOrder = components["schemas"]["NewOrder"];
export type NewSilence = components["schemas"]["NewSilence"];
export type NamedContent = components["schemas"]["NamedContent"];

export const KINDS = ["terrorist", "content"] as const;

/** What the moderator has chosen and typed so far. */
export interface Draft {
  readonly kind: (typeof KINDS)[number] | null;
  readonly authority: string;
  readonly country: string;
  readonly crossBorder: boolean;
  readonly reference: string;
  readonly legalBasis: string;
  /** Times as `YYYY-MM-DD HH:MM` on this device's clock. */
  readonly received: string;
  readonly deadline: string;
  readonly category: Rule | null;
  /** One address on each line. */
  readonly links: string;
  readonly territory: string;
  readonly redress: string;
  /** Until when nobody may tell the person, as a time, or empty. */
  readonly silentUntil: string;
}

export const EMPTY_DRAFT: Draft = {
  kind: null,
  authority: "",
  country: "",
  crossBorder: false,
  reference: "",
  legalBasis: "",
  received: "",
  deadline: "",
  category: null,
  links: "",
  territory: "",
  redress: "",
  silentUntil: "",
};

/** Each part of the form in its order, the hub's pointer to it, and the sentence that stands there. */
const FIELDS = [
  ["kind", "/order/kind", "orders.error.kind"],
  ["authority", "/order/authority", "orders.error.line"],
  ["country", "/order/country", "orders.error.country"],
  ["reference", "/order/reference", "orders.error.line"],
  ["legalBasis", "/order/legal_basis", "orders.error.line"],
  ["received", "/order/received_at", "orders.error.received"],
  ["deadline", "/order/deadline_at", "orders.error.deadline"],
  ["category", "/order/category", "orders.error.category"],
  ["links", "/content", "orders.error.links"],
  ["territory", "/order/territory", "orders.error.text"],
  ["redress", "/order/redress", "orders.error.text"],
  ["silentUntil", "/silent_until", "orders.error.silence"],
] as const satisfies readonly (readonly [keyof Draft, string, AdminMessageId])[];

export type Field = (typeof FIELDS)[number][0];

/** The sentence at `field` if it is one of the `wrong` ones. */
export function errorAt(field: Field, wrong: readonly Field[]): AdminMessageId | undefined {
  return wrong.includes(field) ? FIELDS.find(([name]) => name === field)?.[2] : undefined;
}

/** The Unix seconds of `text`, a time as `YYYY-MM-DD HH:MM` on this device's clock, or `null`. */
export function timeIn(text: string): number | null {
  const parts = /^(\d{4})-(\d\d)-(\d\d)[ T](\d\d):(\d\d)$/.exec(text.trim());
  if (parts === null) return null;
  const [year = 0, month = 0, day = 0, hour = 0, minute = 0] = parts.slice(1).map(Number);
  const time = new Date(year, month - 1, day, hour, minute);
  const read = [time.getMonth() + 1, time.getDate(), time.getHours(), time.getMinutes()];
  // A day or an hour that does not exist would count on into the next one.
  return `${read}` === `${[month, day, hour, minute]}` ? time.getTime() / 1000 : null;
}

/** The time `seconds` as `timeIn` reads it. The seconds past the minute go. */
export function timeText(seconds: number): string {
  const time = new Date(seconds * 1000);
  const two = (part: number) => `${part}`.padStart(2, "0");
  const day = [time.getFullYear(), two(time.getMonth() + 1), two(time.getDate())].join("-");
  return `${day} ${two(time.getHours())}:${two(time.getMinutes())}`;
}

const POST = /^[0-9a-f]{66}$/;
const PAGE = /^[0-9a-f]{32}$/;

/**
 * What the address of one of the people's app's pages names, or `null`. A
 * profile's address holds the handle, which only the hub can turn into the
 * account. A story has the address of the form that reports it.
 */
export function namedBy(address: string): NamedContent | { readonly handle: string } | null {
  let url: URL;
  try {
    url = new URL(address);
  } catch {
    return null;
  }
  if (!/^https?:$/.test(url.protocol)) return null;
  const path = url.pathname.split("/").filter((part) => part !== "");
  const id = path.pop() ?? "";
  switch (path.join("/")) {
    case "post-comments":
    case "likes":
    case "report": {
      const comment = url.searchParams.get("comment");
      if (!POST.test(id) || (comment !== null && !POST.test(comment))) return null;
      return { post_id: id, ...(comment !== null && { comment_id: comment }) };
    }
    case "u": {
      const handle = id.replace(/^(?:@|%40)/i, "").toLowerCase();
      return /^[a-z0-9_.]{3,30}$/.test(handle) ? { handle } : null;
    }
    case "report/story":
      return POST.test(id) ? { story_id: id } : null;
    case "report/profile":
      return PAGE.test(id) ? { account: id } : null;
    case "report/organisation":
    case "organisation-page":
      return PAGE.test(id) ? { organisation_id: id } : null;
    case "report/project":
    case "project":
    case "project-page":
      return PAGE.test(id) ? { project_id: id } : null;
    default:
      return null;
  }
}

/**
 * The address of what a case names in the people's app, without the app's own
 * part, or `null` for what has none and for a profile, whose handle the case shows.
 */
export function pathOf(content: ContentRef): string | null {
  switch (kindOf(content)) {
    case "post":
      return `/post-comments/${content.post_id}`;
    case "comment":
      return `/post-comments/${content.post_id}?comment=${content.comment_id}`;
    case "story":
      return `/report/story/${content.story_id}`;
    case "organisation":
      return `/organisation-page/${content.organisation_id}`;
    case "project":
      return `/project-page/${content.project_id}`;
    default:
      return null;
  }
}

/** The addresses in `links`, one on each line. */
export function linesOf(links: string): string[] {
  return links.split("\n").flatMap((line) => (line.trim() === "" ? [] : [line.trim()]));
}

/** The fields of `draft` that stop the question, in the form's order. */
export function wrongIn(draft: Draft): Field[] {
  const lines = linesOf(draft.links);
  const blank = (["authority", "reference", "legalBasis", "territory", "redress"] as const).filter(
    (field) => draft[field].trim() === "",
  );
  const wrong = new Set<Field>(blank);
  if (draft.kind === null) wrong.add("kind");
  if (!/^[a-z]{2}$/i.test(draft.country.trim())) wrong.add("country");
  if (timeIn(draft.received) === null) wrong.add("received");
  if (draft.kind === "content" && draft.category === null) wrong.add("category");
  if (draft.kind === "content" && draft.deadline.trim() !== "" && timeIn(draft.deadline) === null) {
    wrong.add("deadline");
  }
  if (draft.silentUntil.trim() !== "" && timeIn(draft.silentUntil) === null) {
    wrong.add("silentUntil");
  }
  if (lines.length === 0 || lines.some((line) => namedBy(line) === null)) wrong.add("links");
  return FIELDS.flatMap(([field]) => (wrong.has(field) ? [field] : []));
}

/** The body for `draft`, which names `content`, or `null` while `wrongIn` names a field. */
export function bodyOf(draft: Draft, content: NamedContent[]): NewOrder | null {
  const { kind } = draft;
  const received_at = timeIn(draft.received);
  const silent_until = timeIn(draft.silentUntil);
  if (kind === null || received_at === null || wrongIn(draft).length > 0) return null;
  return {
    order: {
      kind,
      authority: draft.authority.trim(),
      country: draft.country.trim().toUpperCase(),
      cross_border: draft.crossBorder,
      reference: draft.reference.trim(),
      legal_basis: draft.legalBasis.trim(),
      received_at,
      // The hub gives terrorist content its hour.
      ...(kind === "content" && {
        deadline_at: timeIn(draft.deadline),
        category: draft.category,
      }),
      territory: draft.territory.trim(),
      redress: draft.redress.trim(),
    },
    content,
    ...(silent_until !== null && { silent_until }),
  };
}

/** The question before the order is entered. */
export function questionOf(t: Format, { order, content, silent_until }: NewOrder): string {
  const { kind, authority, reference } = order;
  return t("orders.question", {
    ...{ kind, authority, reference, count: content.length },
    ...{ silent: silent_until == null ? "no" : "yes", until: (silent_until ?? 0) * 1000 },
  });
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

/**
 * Whether a letter of the authority can change until when nobody tells the
 * person of the order `view` at the time `now`: while its silence runs, and
 * for an order without one that holds while none of its cases is decided.
 */
export function silenceOpen(
  view: Pick<OrderView, "content" | "ended" | "not_an_order" | "silent_until">,
  now: number,
): boolean {
  if (view.not_an_order) return false;
  if (view.silent_until != null) return view.silent_until > now;
  if (view.ended != null) return false;
  return view.content.every(({ effect }) => effect === "undecided" || effect === "no_case");
}

/** What the hub's answer to the end of an order means: it names no field. */
export const endSentOf = (error: ApiError): Sent<never> => sentWith(error, () => null);

/** What a moderator typed of the letter that changes the silence. */
export interface Letter {
  readonly until: string;
  readonly reference: string;
}

const LETTER = [
  ["until", "/silent_until", "orders.error.silence"],
  ["reference", "/reference", "orders.error.line"],
] as const satisfies readonly (readonly [keyof Letter, string, AdminMessageId])[];

/** The body for `letter`, or the fields that stop it. */
export function silenceOf({ until, reference }: Letter): NewSilence | readonly (keyof Letter)[] {
  const silent_until = timeIn(until);
  if (silent_until !== null && reference.trim() !== "") {
    return { silent_until, reference: reference.trim() };
  }
  return [
    ...(silent_until === null ? (["until"] as const) : []),
    ...(reference.trim() === "" ? (["reference"] as const) : []),
  ];
}

/** The sentence at `field` if it is one of the `wrong` ones. */
export function letterErrorAt(
  field: keyof Letter,
  wrong: readonly (keyof Letter)[],
): AdminMessageId | undefined {
  return wrong.includes(field) ? LETTER.find(([name]) => name === field)?.[2] : undefined;
}

/** What the hub's answer to a letter means. */
export function letterSentOf(error: ApiError): Sent<keyof Letter> {
  return sentWith(error, (problem) => {
    if (!problem.is("invalid_order")) return null;
    const { pointer } = problem.read();
    const field = LETTER.find(([, at]) => at === pointer);
    return field === undefined ? null : { kind: "field", field: field[0] };
  });
}
