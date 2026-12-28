// The answer to an authority's order, which a moderator pastes into a mail
// reply: the forms of annexes II and III of Regulation (EU) 2021/784 for
// terrorist content, and for other content what we did and when. What stands
// in square brackets is left for the moderator.

import type { ApiError } from "@whitespace/api-client";
import { ADMIN_MESSAGES, type AdminMessageId, type Locale } from "@whitespace/i18n/admin";
import { createIntl } from "react-intl";
import { type Sent, sentWith } from "./decision";
import { FIELD_LABELS, type OrderView, plain } from "./words";

type Piece = OrderView["content"][number];

/**
 * Whether the authority has the answer to an order, or it is `due`. Not while
 * a case is `undecided`, never for a mail that no authority wrote, and no more
 * once the order is `over`.
 */
export function answerStateOf(
  view: Pick<OrderView, "answered_at" | "content" | "ended" | "not_an_order">,
): "answered" | "undecided" | "not_needed" | "over" | "due" {
  if (view.not_an_order) return "not_needed";
  if (view.answered_at != null) return "answered";
  if (view.ended != null) return "over";
  if (view.content.some(({ effect }) => effect === "undecided")) return "undecided";
  const forged = view.content.filter((piece) => piece.not_followed === "not_an_order");
  const left = view.content.filter(({ effect }) => effect !== "no_case");
  return forged.length > 0 && forged.length === left.length ? "not_needed" : "due";
}

/** The order `view` answered in `locale`, once every case of it is decided. */
export function answerIn(locale: Locale, view: OrderView): string {
  const intl = createIntl({ locale, messages: ADMIN_MESSAGES[locale] });
  const t = (id: AdminMessageId, values: Record<string, string>) =>
    intl.formatMessage({ id }, values);
  // The mail goes to another place, so each time names its zone.
  const at = (seconds: number) =>
    intl.formatDate(seconds * 1000, {
      ...({ year: "numeric", month: "long", day: "numeric" } as const),
      ...({ hour: "2-digit", minute: "2-digit", timeZoneName: "short" } as const),
    });
  const { order } = view;
  const values = {
    authority: plain(order.authority),
    country: order.country,
    reference: plain(order.reference),
    id: view.order_id,
    received: at(order.received_at),
  };
  const lines = (pieces: readonly Piece[]) =>
    pieces
      .map((piece) => {
        const { post_id, comment_id, story_id, account, organisation_id, project_id } = piece.named;
        const what = t("answer.named", {
          kind: Object.keys(piece.named).sort()[0] ?? "none",
          id: comment_id ?? post_id ?? story_id ?? account ?? organisation_id ?? project_id ?? "",
          post: post_id ?? "",
        });
        // The rest of a profile is still shown.
        const fields = (piece.withheld_fields ?? []).map((field) => t(FIELD_LABELS[field], {}));
        const said =
          fields.length === 0 ? what : t("answer.parts", { what, parts: fields.join(", ") });
        const when = piece.decided_at == null ? "" : at(piece.decided_at);
        return `- ${said}: ${t("answer.effect", { effect: effectOf(piece), at: when })}`;
      })
      .join("\n");
  if (order.kind !== "terrorist") {
    return t("answer.content", { ...values, pieces: lines(view.content) });
  }
  const about = t("answer.about", values);
  const done = view.content.filter(({ effect }) => /^removed/.test(effect));
  const rest = view.content.filter((piece) => !done.includes(piece));
  const box = (...effects: string[]) =>
    rest.some((piece) => effects.includes(effectOf(piece))) ? "x" : " ";
  return [
    ...(done.length > 0 ? [t("answer.annex_2", { about, pieces: lines(done) })] : []),
    ...(rest.length > 0
      ? [
          t("answer.annex_3", {
            about,
            impossible: box("gone", "no_case", "impossible"),
            errors: box("errors"),
            unclear: box("unclear"),
            pieces: lines(rest),
          }),
        ]
      : []),
  ].join("\n\n\n");
}

/**
 * Whether the answer would say that we cannot remove a piece because it was not
 * public here, while members of a private project or its writer may still read it.
 */
export const claimsAbsence = ({ order, content }: OrderView): boolean =>
  order.kind === "terrorist" && content.some(({ effect }) => effect === "no_case");

/** What became of `piece`, or why the order was not followed there. */
const effectOf = (piece: Piece): string => piece.not_followed ?? piece.effect;

/** What the hub's refusal to note the answer means. */
export function answerSentOf(error: ApiError): Sent<never> {
  return sentWith(error, (problem) =>
    problem.is("order_undecided")
      ? { kind: "refused", refusal: "orders.answer_undecided", certain: true }
      : null,
  );
}
