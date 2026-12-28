// A moderator's decision of a case, as pure functions: the body the form
// sends for what the moderator chose, what the question before it says,
// what the hub's refusal means for the form, and what the moderator was
// not shown of the content. The rules are those of section 4 of
// docs/protocol/moderation.md.

import {
  type ApiError,
  type ApiProblem,
  type components,
  knownCode,
  moderationProblemCodes,
} from "@whitespace/api-client";
import { systemClock } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { refusalOf } from "../staff/refusal";
import {
  type AreaView,
  fieldValues,
  type Kind,
  numbersOf,
  type OrderView,
  PROFILE_FIELDS,
  type ProfileField,
  photosOf,
  postParts,
  removedKind,
  type Shown,
} from "./words";

export type NewDecision = components["schemas"]["NewDecision"];
export type NewRemoval = components["schemas"]["NewRemoval"];
export type Outcome = components["schemas"]["Outcome"];
/** What closing an account rests on. */
export type Closing = components["schemas"]["Closing"];
export type Ground = components["schemas"]["Ground"];
/** Why a moderator does not follow an order of an authority. */
export type NotFollowed = components["schemas"]["NotFollowed"];
/** The earlier decisions about the author that count for a measure, as the hub says them. */
export type AuthorRecord = components["schemas"]["AuthorRecord"];
export type Rule = components["schemas"]["ReportCategory"];

/** What follows for a reporter whose report is manifestly unfounded. */
export type UnfoundedMeasure = components["schemas"]["UnfoundedMeasure"];
export type ReportView = components["schemas"]["ReportView"];

/** The outcomes offered for a case that a report, an order or a list of known pictures started. */
export const REPORT_OUTCOMES = ["no_action", "removed"] as const satisfies readonly Outcome[];
/** The outcomes a report case of messages offers: the hub cannot take one back. */
const MESSAGES_OUTCOMES = ["no_action", "warned"] as const satisfies readonly Outcome[];
/** The outcomes an appeal case offers. */
export const APPEAL_OUTCOMES = [
  "appeal_upheld",
  "appeal_rejected",
] as const satisfies readonly Outcome[];
/** Why an order is not followed, in the protocol's order. */
const NOT_FOLLOWED = [
  "gone",
  "errors",
  "unclear",
  "impossible",
  "owner",
  "not_an_order",
] as const satisfies readonly NotFollowed[];
/** The ways to close an account. */
const CLOSINGS = ["after_suspension", "grave"] as const satisfies readonly Closing[];
/** The grounds and rules the form offers, in the protocol's order. */
export const GROUNDS = ["illegal", "guideline"] as const satisfies readonly Ground[];
export const RULES = [
  "violence_or_threat",
  "harassment",
  "hate",
  "sexual_content",
  "child_sexual_abuse",
  "self_harm",
  "fraud",
  "intellectual_property",
  "privacy",
  "spam",
  "unlabelled_ad",
  "other",
] as const satisfies readonly Rule[];
/** The rules a place can be taken off by: it says of somebody else where they are, or it does not fit. */
export const AREA_RULES = ["other", "privacy"] as const satisfies readonly Rule[];

/**
 * The hub's limits of section 4, counted in characters (code points) as
 * the hub counts them. Neither the generated client nor
 * `@whitespace/crypto` exports them, so they live here, and the hub's
 * refusal with its pointer stays the last word.
 */
export const EXPLANATION_MAX = 2000;
export const LAW_MAX = 200;
export const SUSPENSION_MAX_DAYS = 184;
/** The numbers of days the form offers to press. */
export const SUSPENSION_DAYS = ["3", "7", "30", "90"] as const;

/** For how many days the hub sets the reports of a person aside. */
export const SET_ASIDE_DAYS = 30;

const DAY = 86_400;
/**
 * How far an end stays inside the hub's 1 to 184 days, in seconds: the hub
 * counts from its own clock when the decision arrives. It takes a request
 * signed up to 5 minutes off that clock, and 10 more leave time to read the
 * question.
 */
const SUSPENSION_MARGIN = 900;

/** What the moderator has chosen and typed so far. */
export interface Draft {
  readonly outcome: Outcome | null;
  /** What orders of authorities name the content for, `terrorist` if one of several does, and why they are not followed. */
  readonly ordered: OrderView["order"]["kind"] | null;
  readonly notFollowed: NotFollowed | null;
  /** Whether one of the orders forbids to tell the author, who would notice a measure beside the removal. */
  readonly silent: boolean;
  /** The pictures of the content that a list of known pictures knows, and whether they are those it knows. */
  readonly known: readonly string[];
  readonly matched: boolean | null;
  /** The parts of a profile chosen as at fault, in any order. */
  readonly fields: readonly ProfileField[];
  /** The places of the messages chosen as at fault, from 0, in any order. */
  readonly messages: readonly number[];
  readonly ground: Ground | null;
  readonly law: string;
  readonly rule: Rule | null;
  readonly delist: boolean;
  readonly terrorist: boolean;
  /** Whether the author is suspended as well, for `days` as typed, or their account closed, which rests on `closing`. */
  readonly sanction: "suspend" | "close" | null;
  readonly days: string;
  readonly closing: Closing | null;
  readonly explanation: string;
  /** What `explanation` gives way to while `staysInternal`, so words for the team never become the author's. */
  readonly reason: string;
  /** The reports called manifestly unfounded, by report id. */
  readonly unfounded: Readonly<Record<string, UnfoundedMeasure>>;
}

export const EMPTY_DRAFT: Draft = {
  outcome: null,
  ordered: null,
  notFollowed: null,
  silent: false,
  known: [],
  matched: null,
  fields: [],
  messages: [],
  ground: null,
  law: "",
  rule: null,
  delist: false,
  terrorist: false,
  sanction: null,
  days: "",
  closing: null,
  explanation: "",
  reason: "",
  unfounded: {},
};

/**
 * The draft a case with `orders` starts with, whose pictures `known` a list of
 * known pictures knows. The outcome stays for the
 * moderator to choose. A removal is one of illegal content by the legal basis
 * of the order that was entered last, and keeps the copy that an order against
 * terrorist content asks for. `now` says which silence still runs.
 */
export function draftFor(
  orders: readonly OrderView[],
  known: readonly string[] = [],
  now: number = systemClock(),
): Draft {
  const [last] = orders;
  if (last === undefined) return { ...EMPTY_DRAFT, known };
  const terrorist = orders.some(({ order }) => order.kind === "terrorist");
  return {
    ...EMPTY_DRAFT,
    known,
    ordered: terrorist ? "terrorist" : "content",
    ground: "illegal",
    law: last.order.legal_basis,
    terrorist,
    silent: orders.some(({ silent_until }) => (silent_until ?? 0) > now),
  };
}

/**
 * What the form chooses once a moderator says whether the pictures are those
 * that the list knows, each for them to change: for a right match a removal of
 * illegal content that delists the media and closes the account, if its author,
 * of whom `record` tells, still has one. Of a page, whose parts `offered` names,
 * the picture alone.
 */
export function matchedDraft(
  matched: boolean,
  record: AuthorRecord | null,
  offered: readonly ProfileField[] = [],
): Partial<Draft> {
  const closes = matched && record !== null;
  return {
    matched,
    fields: matched && offered.includes("picture") ? ["picture"] : [],
    ground: matched ? "illegal" : null,
    delist: matched,
    sanction: closes ? "close" : null,
    closing: closes ? "grave" : null,
  };
}

/** A part of the form that a sentence can stand at. */
export type Field =
  | "outcome"
  | "matched"
  | "not_followed"
  | "fields"
  | "messages"
  | "ground"
  | "law"
  | "rule"
  | "delist_media"
  | "suspend_until"
  | "close_account"
  | "unfounded"
  | "explanation";

/** The sentence at each field, for the form's own check and for the hub's pointer alike. */
export const FIELD_ERRORS = {
  outcome: "decide.error.outcome",
  matched: "decide.error.matched",
  not_followed: "decide.error.not_followed",
  fields: "decide.error.fields",
  messages: "decide.error.messages",
  ground: "decide.error.ground",
  law: "decide.error.law",
  rule: "decide.error.rule",
  delist_media: "decide.error.delist_media",
  suspend_until: "decide.error.suspend_until",
  close_account: "decide.error.close_account",
  unfounded: "decide.error.unfounded",
  explanation: "decide.error.explanation",
} as const satisfies Record<Field, AdminMessageId>;

const CONTROL = /\p{Cc}/u;
const CONTROL_BUT_LINES = /[^\P{Cc}\n\t]/u;
const SEPARATOR = /[\u2028\u2029]/;

/** Whether `text` says something in at most `max` characters, counted as the hub does. */
export function fits(text: string, max: number): boolean {
  return text.trim() !== "" && [...text].length <= max;
}

/** Whether `text` keeps the rule of a decision's explanation, which a complaint's reasons share. */
export function explanationFits(text: string): boolean {
  return fits(text, EXPLANATION_MAX) && !CONTROL_BUT_LINES.test(text);
}

/**
 * The outcomes the form offers for a case that `startedBy` started, or none
 * for an unknown kind. `lesser` are those of `lesserOutcomesOf`, where no
 * order of an authority names the content.
 */
export function caseOutcomesFor(
  startedBy: string,
  kind: string | null = null,
  lesser: readonly Outcome[] = [],
): readonly Outcome[] {
  if (startedBy === "appeal") return kind === "comment" ? APPEAL_OUTCOMES : [];
  if (["report", "order", "scan"].includes(startedBy)) {
    if (kind === "messages") return MESSAGES_OUTCOMES;
    return [...REPORT_OUTCOMES, ...lesser];
  }
  return [];
}

/** The outcomes that leave `content` up: its topic or its place taken off, or the mark of an advertisement. */
export function lesserOutcomesOf(content: Shown): readonly Outcome[] {
  return [
    ...(topicOf(content) !== null ? (["topic_removed"] as const) : []),
    ...(areaOf(content) !== null ? (["area_removed"] as const) : []),
    ...(lacksLabel(content) ? (["marked_as_ad"] as const) : []),
  ];
}

/** The topic of `content` that a decision can take off, or `null` for a post without one and for anything else. */
export function topicOf(content: Shown): string | null {
  return content.kind === "post" ? (content.topic ?? null) : null;
}

/** The place of `content` that a decision can take off, as its topic. */
export function areaOf(content: Shown): AreaView | null {
  return content.kind === "post" ? (content.area ?? null) : null;
}

/** Whether a decision can mark `content` as an advertisement: a post or a story without its author's label and without the mark. */
export function lacksLabel(content: Shown): boolean {
  if (content.kind === "post") {
    const { read, markedAsAd } = content;
    return read?.kind === "verified" && !read.post.paidPartnership && !markedAsAd;
  }
  if (content.kind !== "story" || content.shown?.kind !== "story") return false;
  const { story, state, markedAsAd } = content.shown;
  return state === "live" && !story.paidPartnership && !markedAsAd;
}

/**
 * The reasons not to follow `orders` that the staff member `me` can give. That
 * no authority ordered it, only somebody who entered none of them.
 */
export function notFollowedFor(orders: readonly OrderView[], me: string): readonly NotFollowed[] {
  const own = orders.some(({ staff }) => staff === me);
  return NOT_FOLLOWED.filter((reason) => reason !== "not_an_order" || !own);
}

/** Whether `outcome` finds the content at fault, and so takes a ground and can restrict its author. */
export function findsFault(outcome: Outcome | null): outcome is "removed" | "warned" {
  return outcome === "removed" || outcome === "warned";
}

/**
 * What a removal on `ground` can do to the account of the author with
 * `record`: whether it can suspend it, and the ways it can close it. Of a
 * profile, `fields`, those chosen, must hold one sent after what the measure
 * rests on. The hub says what the earlier decisions allow, and `grave` goes
 * with illegal content alone. Nothing without a ground or without an author.
 */
export function offeredSanctions(
  ground: Ground | null,
  record: AuthorRecord | null,
  fields: readonly ProfileField[] = [],
): { readonly suspend: boolean; readonly closings: readonly Closing[] } {
  if (ground === null || record === null) return { suspend: false, closings: [] };
  return {
    suspend: restsOnIllegal(ground, record, fields) || follows(record.after_removals, fields),
    closings: CLOSINGS.filter((closing) =>
      closing === "grave" ? ground === "illegal" : follows(record.after_suspension, fields),
    ),
  };
}

/** Whether content of which `fields` are chosen came after a measure, as the hub says in `after`. */
function follows(
  after: readonly ProfileField[] | null | undefined,
  fields: readonly ProfileField[],
): boolean {
  if (after === null || after === undefined) return false;
  return fields.length === 0 || fields.some((field) => after.includes(field));
}

const restsOnIllegal = (ground: Ground, record: AuthorRecord, fields: readonly ProfileField[]) =>
  ground === "illegal" && follows(record.after_illegal, fields);

/** What a suspension with a removal on `ground` would rest on, or why the form offers none. */
export function suspensionBasisOf(
  ground: Ground,
  record: AuthorRecord,
  fields: readonly ProfileField[] = [],
): AdminMessageId {
  if (!offeredSanctions(ground, record, fields).suspend) return `decide.no_suspension_${ground}`;
  return restsOnIllegal(ground, record, fields)
    ? "decide.suspends_after_illegal"
    : "decide.suspends_after_repeated";
}

/**
 * What an outcome does, where its name does not say it: for an appeal's
 * outcomes, for the removal of a post that is gone, for that of a story,
 * which takes nothing down once the story ended, for the removal of a
 * profile, which hides the parts chosen and leaves the account, and for that
 * of the page of an organisation or a project, which touches no account. Where the
 * removal of a post or a story leaves its author without a statement,
 * `suspends`, whether the form offers a suspension or a closing now, adds
 * that either brings a statement. Nothing of a removal once no action is `chosen`.
 */
export function outcomeHintOf(
  t: Format,
  outcome: Outcome,
  content: Shown,
  suspends: boolean,
  chosen: Outcome | null = null,
): string | null {
  if (outcome === "appeal_upheld" || outcome === "appeal_rejected") {
    return t(`decide.outcome_${outcome}_hint`);
  }
  if (outcome === "topic_removed" || outcome === "area_removed")
    return t(`decide.outcome_${outcome}_hint`);
  if (outcome === "marked_as_ad")
    return t("decide.outcome_marked_as_ad_hint", { kind: content.kind });
  if (outcome !== "removed" || chosen === "no_action") return null;
  if (content.kind === "profile") {
    const { shown } = content;
    const state = shown?.kind === "profile" ? shown.state : (shown?.kind ?? "loading");
    return t("decide.outcome_removed_profile_hint", { state });
  }
  if (content.kind === "organisation" || content.kind === "project") {
    const { shown } = content;
    const state = shown?.kind === "page" ? shown.state : (shown?.kind ?? "loading");
    return t(`decide.outcome_removed_${content.kind}_hint`, { state });
  }
  if (content.kind === "request") {
    const { shown } = content;
    const state = shown?.kind === "request" ? shown.state : (shown?.kind ?? "loading");
    return t("decide.outcome_removed_request_hint", { state });
  }
  const suspend = suspends ? "yes" : "no";
  if (content.kind === "post" && content.read?.kind === "not_found") {
    return t("decide.outcome_removed_post_gone_hint", { suspend });
  }
  if (content.kind !== "story") return null;
  const { shown } = content;
  const state = shown === null ? "loading" : "state" in shown ? shown.state : shown.kind;
  return t("decide.outcome_removed_story_hint", { state, suspend });
}

/** Whether the page knows that a removal of `content` takes nothing down and gives its author no statement. */
function takesNothing(content: Shown): boolean {
  switch (content.kind) {
    case "post":
      return content.read?.kind === "not_found";
    case "comment":
    case "profile":
      return content.shown?.kind === "gone";
    case "story": {
      const { shown } = content;
      return (
        shown !== null && (shown.kind === "gone" || ("state" in shown && shown.state === "ended"))
      );
    }
    case "organisation":
    case "project":
      return content.shown?.kind === "page" && content.shown.state === "gone";
    case "request": {
      const { shown } = content;
      return shown?.kind === "gone" || (shown?.kind === "request" && shown.state === "gone");
    }
    case "messages":
      return false;
  }
}

/**
 * Whether nobody but staff reads the words of the decision `draft` holds on
 * `content`: those of no action, and those of a removal that takes nothing
 * down and leaves the author's account alone, unless it removes a post, a
 * comment or a story as terrorist content. Reporters never read them.
 */
export function staysInternal(draft: Draft, content: Shown): boolean {
  if (draft.outcome === "no_action") return true;
  if (draft.outcome !== "removed" || draft.sanction !== null) return false;
  const byAuthor = ["post", "comment", "story"].includes(content.kind);
  return takesNothing(content) && !(byAuthor && draft.ground === "illegal" && draft.terrorist);
}

/**
 * Whether the form offers to delist the media of `content`, which orders of
 * authorities name as `by` says. Not for a comment, a profile, a page or a request, which have none,
 * nor for messages without a photo, nor for a post or a story the page knows to hold none, or to have ended or
 * gone: the hub then delists nothing. Not by an order against terrorist
 * content, which can turn out wrong, nor by one that nobody may tell of. A part of a post this version cannot
 * show may be media.
 */
export function offersDelisting(
  content: Shown,
  by: Pick<Draft, "ordered" | "silent"> = EMPTY_DRAFT,
): boolean {
  if (takesNothing(content) || by.ordered === "terrorist" || by.silent) return false;
  switch (content.kind) {
    case "post": {
      if (content.read?.kind !== "verified") return true;
      const { texts } = postParts(content.read.post.blocks);
      return content.read.post.blocks.length > texts.length;
    }
    case "comment":
    case "profile":
    case "organisation":
    case "project":
    case "request":
      return false;
    case "messages":
      return photosOf(content.shown) > 0;
    case "story": {
      const { shown } = content;
      return shown !== null && (shown.kind !== "story" || shown.story.content.kind !== "text");
    }
  }
}

/** Whether `draft` takes the photos of the chosen messages off the platform and none of them has one. */
function delistsNoPhoto(draft: Draft, content: Shown): boolean {
  const { ground, delist, messages } = draft;
  if (content.kind !== "messages" || ground !== "illegal" || !delist) return false;
  const all = content.shown?.kind === "messages" ? content.shown.messages : [];
  return offersDelisting(content, draft) && !messages.some((place) => all[place]?.photo != null);
}

/**
 * The parts of a profile a removal of `content` can name: not the bio of a
 * profile the page knows to have had none at the report. Of an organisation or
 * a project the picture, which can go alone. None for other content.
 */
export function offeredFields(content: Shown): readonly ProfileField[] {
  if (content.kind === "organisation" || content.kind === "project") {
    const { shown } = content;
    return shown?.kind === "page" && shown.pictures.reported != null ? ["picture"] : [];
  }
  if (content.kind !== "profile") return [];
  const words = content.shown?.kind === "profile" ? content.shown.reported : null;
  return PROFILE_FIELDS.filter((field) => words === null || words[field] != null);
}

/**
 * When a suspension of `days`, as typed, ends if it is decided at `now`,
 * both in seconds since the Unix epoch, or `null` for anything but a whole
 * number of days from 1 to 184.
 */
export function suspensionEnd(days: string, now: number): number | null {
  const count = /^[1-9]\d{0,2}$/.test(days.trim()) ? Number(days) : 0;
  if (count < 1 || count > SUSPENSION_MAX_DAYS) return null;
  const shortest = DAY + SUSPENSION_MARGIN;
  const longest = SUSPENSION_MAX_DAYS * DAY - SUSPENSION_MARGIN;
  return now + Math.min(Math.max(count * DAY, shortest), longest);
}

/**
 * The body for `draft` on `content`, decided at `now`, holding only the members its outcome
 * and ground take, since the hub refuses a member that does not belong,
 * and `delist_media` only where the form offers it now: a box ticked
 * before a later read of the content counts for nothing. `suspend_until` is
 * there only for a suspension chosen, and `close_account` for a closing. An appeal outcome takes only an
 * explanation. Or the fields that break a rule of section 4.
 */
export function bodyOf(
  draft: Draft,
  content: Shown,
  now: number,
):
  | { readonly ok: true; readonly body: NewDecision }
  | { readonly ok: false; readonly fields: Field[] } {
  const fields: Field[] = [];
  const { outcome, ground, rule, law } = draft;
  const explanation = staysInternal(draft, content) ? draft.reason : draft.explanation;
  const offered = offeredFields(content);
  const atFault = offered.filter((field) => draft.fields.includes(field));
  const known = draft.known.length > 0;
  if (outcome === null) fields.push("outcome");
  const refuses = outcome === "no_action" && draft.ordered !== null;
  if (refuses && draft.notFollowed === null) fields.push("not_followed");
  const unnamed = content.kind === "profile" && atFault.length === 0;
  if (outcome === "removed" && known && draft.matched === null) fields.push("matched");
  // What the list knows of a page is its picture, so a right match removes that.
  const spared = known && draft.matched === true && offered.includes("picture");
  if (outcome === "removed" && (unnamed || (spared && !atFault.includes("picture")))) {
    fields.push("fields");
  }
  const acts = findsFault(outcome);
  if (outcome === "warned" && draft.messages.length === 0) fields.push("messages");
  if (acts && ground === null) fields.push("ground");
  if (acts && delistsNoPhoto(draft, content)) fields.push("delist_media");
  const lawOk = fits(law, LAW_MAX) && !CONTROL.test(law) && !SEPARATOR.test(law);
  if (acts && ground === "illegal" && !lawOk) fields.push("law");
  if (acts && ground === "guideline" && rule === null) fields.push("rule");
  const { closing } = draft;
  // A page names nobody the hub could suspend.
  const page = content.kind === "organisation" || content.kind === "project";
  const sanction = page || draft.silent ? null : draft.sanction;
  const until = sanction === "suspend" ? suspensionEnd(draft.days, now) : null;
  if (acts) {
    if (sanction === "suspend" && until === null) fields.push("suspend_until");
    if (sanction === "close" && closing === null) fields.push("close_account");
  }
  const areaRule = AREA_RULES.find((value) => value === rule);
  if (outcome === "area_removed" && areaRule === undefined) fields.push("rule");
  if (!explanationFits(explanation)) fields.push("explanation");
  if (fields.length > 0 || outcome === null) return { ok: false, fields };
  if (outcome === "topic_removed") {
    // The guidelines name no rule of their own for a topic: the explanation says why.
    const topic = topicOf(content);
    return { ok: true, body: { outcome, topic, ground: "guideline", rule: "other", explanation } };
  }
  if (outcome === "area_removed") {
    const area = areaOf(content)?.id ?? null;
    return {
      ok: true,
      body: { outcome, area, ground: "guideline", rule: areaRule ?? null, explanation },
    };
  }
  if (outcome === "marked_as_ad") {
    return { ok: true, body: { outcome, ground: "guideline", rule: "unlabelled_ad", explanation } };
  }
  const about = known ? { known_images: [...draft.known] } : {};
  if (!acts) {
    const why = { ...about, ...(refuses && { not_followed: draft.notFollowed }) };
    const { unfounded } = draft;
    const of = outcome === "no_action" && Object.keys(unfounded).length > 0 ? { unfounded } : {};
    return { ok: true, body: { outcome, ...why, explanation, ...of } };
  }
  const messages = draft.messages.toSorted((one, other) => one - other);
  const named = {
    ...about,
    ...(known && { matched: draft.matched }),
    ...(atFault.length > 0 && { fields: atFault }),
    ...(outcome === "warned" && { messages }),
  };
  const suspend = until === null ? {} : { suspend_until: until };
  const close = sanction === "close" && closing !== null ? { close_account: closing } : {};
  if (ground === "illegal") {
    const delist = offersDelisting(content, draft) ? { delist_media: draft.delist } : {};
    const marked = draft.terrorist ? { terrorist: true } : {};
    return {
      ok: true,
      body: {
        ...{ outcome, ...named, ground, law, ...delist, ...marked, ...suspend, ...close },
        explanation,
      },
    };
  }
  return {
    ok: true,
    body: { outcome, ...named, ground, rule, ...suspend, ...close, explanation },
  };
}

/**
 * The members of a removal for `draft` on `content`, whatever
 * outcome it holds, as a reversal of a reporter's complaint sends them
 * (section 8.4), which takes no suspension and no closing, checked by the rules of a
 * case's removal; or the fields that break one.
 */
export function removalOf(
  draft: Draft,
  content: Shown,
):
  | { readonly ok: true; readonly removal: NewRemoval }
  | { readonly ok: false; readonly fields: Field[] } {
  const outcome = content.kind === "messages" ? "warned" : "removed";
  const checked = bodyOf({ ...draft, outcome, sanction: null }, content, 0);
  if (!checked.ok) return checked;
  const { outcome: _taken, ...removal } = checked.body;
  return { ok: true, removal };
}

/** Formats an admin message, as `useText` does. */
export type Format = (id: AdminMessageId, values?: Record<string, string | number>) => string;

/**
 * What the question before the decision on content of `kind` says: the
 * decision in words, for a profile what it removes and what stays, with the
 * `days` typed and the end of a suspension it makes, or what closing the
 * account means, the place it takes off by its name `area`, whether the pictures are those that a list knows, for no action what follows for the reporters of unfounded
 * reports, then that it is final.
 */
export function questionOf(
  t: Format,
  body: NewDecision,
  kind: Kind,
  days: string,
  area = "",
): string {
  const of = removedKind(kind, body.fields);
  const rule = t(`category.${body.rule ?? "other"}`);
  const delist = body.delist_media === true ? "yes" : "no";
  const ground = body.ground ?? "guideline";
  const warned = { ...numbersOf(body.messages ?? []), ground, rule, delist };
  const decision =
    body.outcome !== "removed"
      ? t(`decide.question_${body.outcome}`, {
          kind,
          topic: body.topic ?? "",
          area,
          ...warned,
        })
      : body.ground === "guideline"
        ? t("decide.question_guideline", { kind: of, rule })
        : t(delist === "yes" ? "decide.question_delist" : "decide.question_illegal", {
            kind: of,
            media: body.delist_media === undefined ? "no" : "yes",
          });
  const matched = body.matched ? "yes" : "no";
  const basis = body.close_account ?? null;
  const closes = basis === null ? "no" : "yes";
  const parts =
    body.fields === undefined || of === "picture"
      ? ""
      : ` ${t("decide.question_fields", { ...fieldValues(t, body.fields), closes })}`;
  const closing = basis === null ? "" : ` ${t("decide.question_close", { kind, basis, matched })}`;
  const suspension =
    body.suspend_until == null
      ? ""
      : ` ${t("decide.question_suspend", { kind, days: Number(days), until: body.suspend_until * 1000 })}`;
  const kept = body.terrorist === true ? ` ${t("decide.question_terrorist")}` : "";
  const known =
    body.known_images === undefined ? "" : ` ${t("decide.question_matched", { matched })}`;
  const why =
    body.not_followed == null
      ? ""
      : ` ${t("decide.question_not_followed", { reason: t(`not_followed.${body.not_followed}`) })}`;
  const measures = Object.values(body.unfounded ?? {});
  const count = (of: UnfoundedMeasure) => measures.filter((measure) => measure === of).length;
  const unfounded =
    measures.length === 0
      ? ""
      : ` ${t("decide.question_unfounded", {
          count: measures.length,
          warned: count("warned"),
          aside: count("set_aside"),
          days: SET_ASIDE_DAYS,
        })}`;
  return `${decision}${known}${why}${kept}${parts}${suspension}${closing}${unfounded} ${t("decide.question_once")}`;
}

/** What the hub's answer means for a form that sends once, whose fields are `F`. */
export type Sent<F> =
  /** No answer, or one that is not the hub's: the hub may hold the decision, so a retry sends the same body. */
  | { readonly kind: "lost" }
  /** Decided before: by another moderator, or by this one otherwise. */
  | { readonly kind: "first" }
  /** `invalid_decision` with a pointer the form has a field for. */
  | { readonly kind: "field"; readonly field: F }
  /** Refused, with the sentence the form shows. `certain` means the first try did not stand, so a retry returns to editing. */
  | { readonly kind: "refused"; readonly refusal: AdminMessageId; readonly certain?: true };

/**
 * The meaning of `error` for a decision, given what `own` makes of the
 * hub's problems that are particular to the route.
 */
export function sentWith<F>(
  error: ApiError,
  own: (problem: ApiProblem) => Sent<F> | null,
): Sent<F> {
  // An answer that is no problem document of the hub (a gateway's timeout
  // page, a body that does not parse) says nothing of whether the hub
  // recorded the decision, so it counts as lost, as no answer does. So
  // does a server error with no code this mapping knows, such as the hub's
  // own timeout, which can come after the decision was recorded.
  if (error.kind === "network" || error.kind === "response") return { kind: "lost" };
  if (error.kind === "problem") {
    const meant = own(error);
    if (meant !== null) return meant;
    if (knownCode(error, moderationProblemCodes) === null && error.status >= 500) {
      return { kind: "lost" };
    }
  }
  return { kind: "refused", refusal: refusalOf(error) };
}

const POINTERS = new Map<string | null, Field>([
  ["/explanation", "explanation"],
  ["/fields", "fields"],
  ["/messages", "messages"],
  ["/ground", "ground"],
  ["/matched", "matched"],
  ["/law", "law"],
  ["/rule", "rule"],
  ["/delist_media", "delist_media"],
  ["/suspend_until", "suspend_until"],
  ["/close_account", "close_account"],
  ["/unfounded", "unfounded"],
]);

/** The field a refusal's pointer names, below `prefix`, or `null` for a pointer the form has no field for. */
export function fieldAt(pointer: string | null, prefix = ""): Field | null {
  if (pointer === null || !pointer.startsWith(prefix)) return null;
  return POINTERS.get(pointer.slice(prefix.length)) ?? null;
}

/** Where the hub refuses a decision that leaves an order of an authority unanswered. */
const ORDERED = new Set<string | null>([
  "/outcome",
  "/not_followed",
  "/ground",
  "/terrorist",
  "/delist_media",
]);

/** What the hub's answer to the decision `body` of a case means. `case_closed` is a decision made first. */
export function sentOf(error: ApiError, body?: Pick<NewDecision, "outcome">): Sent<Field> {
  return sentWith(error, (problem) => {
    if (problem.is("case_closed")) return { kind: "first" };
    if (problem.is("case_changed"))
      return { kind: "refused", refusal: "decide.known_meanwhile", certain: true };
    if (problem.is("busy")) return { kind: "refused", refusal: "decide.busy", certain: true };
    if (problem.is("cannot_publish"))
      return { kind: "refused", refusal: "decide.cannot_publish", certain: true };
    // The hub gives a decision that stands back before it looks for the
    // warnings or the suspension, so this says that none does, on a retry too.
    if (problem.is("no_prior_warning"))
      return { kind: "refused", refusal: "decide.no_prior_warning", certain: true };
    if (problem.is("no_repeated_breaches"))
      return { kind: "refused", refusal: "decide.no_repeated_breaches", certain: true };
    if (problem.is("no_prior_suspension"))
      return { kind: "refused", refusal: "decide.no_prior_suspension", certain: true };
    if (!problem.is("invalid_decision")) return null;
    const { pointer } = problem.read();
    if (pointer === "/outcome" && body?.outcome === "marked_as_ad")
      return { kind: "refused", refusal: "decide.not_marked", certain: true };
    // The form keeps these rules of every order it shows, so another joined the case.
    if (ORDERED.has(pointer))
      return { kind: "refused", refusal: "decide.ordered_meanwhile", certain: true };
    if (pointer === "/topic")
      return { kind: "refused", refusal: "decide.topic_changed", certain: true };
    if (pointer === "/area")
      return { kind: "refused", refusal: "decide.area_changed", certain: true };
    const field = fieldAt(pointer);
    return field === null ? null : { kind: "field", field };
  });
}

/** What the hub's answer to the end of a suspension means. */
export function endSentOf(error: ApiError): Sent<"reasons"> {
  return sentWith(error, (problem) => {
    if (problem.is("suspension_not_running"))
      return { kind: "refused", refusal: "suspension.not_running", certain: true };
    return problem.is("invalid_decision") ? { kind: "field", field: "reasons" } : null;
  });
}

/** How many images of `content` this page could show and did not, in this visit of the case. */
export function unseenImagesOf(content: Shown): number {
  switch (content.kind) {
    case "post": {
      const { read, seen } = content;
      return read?.kind === "verified" ? Math.max(postParts(read.post.blocks).images - seen, 0) : 0;
    }
    case "comment":
    case "profile":
    case "organisation":
    case "project":
    case "request":
      return 0;
    case "messages":
      return Math.max(photosOf(content.shown) - content.seen, 0);
    case "story": {
      const { shown, seen } = content;
      return shown?.kind === "story" && shown.story.content.kind === "image" && seen === 0 ? 1 : 0;
    }
  }
}

/**
 * What the moderator decides without having seen here, as one message, or
 * `null` when the content verified and every part of it showed, and while
 * its read runs. An image that failed to show counts as not seen, and so
 * does, as a part, a video or a sound that never played. The
 * removal may still be sent: the reports may suffice.
 */
export function unseenOf(t: Format, content: Shown): string | null {
  const { kind } = content;
  let parts = 0;
  switch (kind) {
    case "post": {
      if (content.read === null) return null;
      if (content.read.kind !== "verified") return t("decide.unseen_post", { kind });
      const { recordings, unsupported } = postParts(content.read.post.blocks);
      parts = unsupported + Math.max(recordings.length - content.played, 0);
      break;
    }
    case "comment":
      return content.shown === null || content.shown.kind === "text"
        ? null
        : t("decide.unseen_comment", { reason: content.shown.kind });
    case "story":
      if (content.shown === null) return null;
      if (content.shown.kind !== "story") return t("decide.unseen_post", { kind });
      if (content.shown.story.content.kind === "video" && content.played === 0) parts = 1;
      break;
    case "profile":
      return content.shown === null || content.shown.kind === "profile"
        ? null
        : t("decide.unseen_post", { kind });
    case "organisation":
    case "project":
      return content.shown?.kind === "failed" ? t("decide.unseen_post", { kind }) : null;
    case "request":
      return content.shown === null || content.shown.kind === "request"
        ? null
        : t("decide.unseen_post", { kind });
    case "messages":
      if (content.shown === null) return null;
      if (content.shown.kind !== "messages") return t("decide.unseen_post", { kind });
      break;
  }
  const images = unseenImagesOf(content);
  return images === 0 && parts === 0 ? null : t("decide.unseen_parts", { kind, images, parts });
}
