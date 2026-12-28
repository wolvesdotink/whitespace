// What the moderation screens say about a case, as pure functions of the
// hub's answers, so the logic has cases of its own without a browser.

import type { components } from "@whitespace/api-client";
import type {
  CaseCommentRead,
  CasePostRead,
  CaseStoryRead,
  PostBlock,
  PostRead,
  PublishedComment,
  StaffClient,
  VerifiedStory,
} from "@whitespace/crypto";
import { ADMIN_MESSAGES, type AdminMessageId } from "@whitespace/i18n/admin";
import type { IntlShape } from "react-intl";
import { type Refusal, refusalOf } from "../staff/refusal";

export type CaseSummary = components["schemas"]["CaseSummary"];
export type CaseList = components["schemas"]["CaseList"];
export type CaseView = components["schemas"]["CaseView"];
export type Decision = components["schemas"]["DecisionView"];
export type ContentRef = components["schemas"]["ContentRef"];
export type OrderView = components["schemas"]["OrderView"];

/** What a case names, of the kinds this version can show. */
export type Kind =
  | "post"
  | "comment"
  | "story"
  | "profile"
  | "organisation"
  | "project"
  | "request"
  | "messages";

/**
 * What a case names, or `null` for a kind this version does not know, and
 * for a comment, a story, an organisation, a project or a request without its id. The kind is read as a
 * string, see `wordFor`: a later hub may add kinds.
 */
export function kindOf(content: ContentRef): Kind | null {
  const kind: string = content.kind;
  switch (kind) {
    case "post":
    case "profile":
    case "messages":
      return kind;
    case "comment":
      return content.comment_id == null ? null : kind;
    case "story":
      return content.story_id == null ? null : kind;
    case "organisation":
      return content.organisation_id == null ? null : kind;
    case "project":
      return content.project_id == null ? null : kind;
    case "request":
      return content.collaboration_request_id == null ? null : kind;
    default:
      return null;
  }
}

/**
 * The account that wrote what a case names, as the messages take it: its
 * id, or `none` once the account was deleted, which the message says.
 */
export function authorOf(content: ContentRef): string {
  return content.author ?? "none";
}

/** As `authorOf`, with the handle the author has now, for one with a profile. */
export function accountOf({ content, author_handle }: CaseView): string {
  const author = authorOf(content);
  return author_handle == null ? author : `${author} (@${plain(author_handle)})`;
}

/**
 * The case id in a reference as people quote it: with spaces, in capitals,
 * or after its label as the statement prints it. `null` for anything else.
 */
export function caseIdIn(text: string): string | null {
  return /^(?:[^:]*:)?([0-9a-f]{32})\.?$/.exec(text.replace(/\s/g, "").toLowerCase())?.[1] ?? null;
}

/** Whether the case is closed. The state is read as a string, see `wordFor`. */
export function closed(view: CaseView): boolean {
  const state: string = view.state;
  return state === "closed";
}

/** A time of the hub, seconds since the Unix epoch, in the reader's words. */
export function when(intl: IntlShape, seconds: number): string {
  return intl.formatDate(seconds * 1000, { dateStyle: "medium", timeStyle: "short" });
}

/**
 * What a row of the queue says: whether an authority ordered it and by when,
 * whether a list of known pictures started it,
 * what the case names, when it opened, how many reports, whether one says
 * illegal, and every category they named.
 */
export function caseRow(intl: IntlShape, summary: CaseSummary): string {
  const startedBy: string = summary.started_by;
  // An appeal is of a comment; one of anything else is a kind this version does not know.
  if (startedBy === "appeal" && kindOf(summary.content) === "comment") {
    return intl.formatMessage(
      { id: "moderation.row_appeal" },
      { opened: when(intl, summary.opened_at) },
    );
  }
  if (!["report", "order", "scan"].includes(startedBy)) {
    return intl.formatMessage(
      { id: "moderation.row_unknown" },
      { opened: when(intl, summary.opened_at) },
    );
  }
  const id =
    startedBy === "scan"
      ? "moderation.row_scan"
      : summary.illegal
        ? "moderation.row_illegal"
        : "moderation.row";
  const row = intl.formatMessage(
    { id },
    {
      kind: kindOf(summary.content) ?? "other",
      opened: when(intl, summary.opened_at),
      count: summary.report_count,
    },
  );
  const t = (message: AdminMessageId) => intl.formatMessage({ id: message });
  const parts = [row];
  if (summary.ordered) {
    const due = summary.deadline_at == null ? "none" : when(intl, summary.deadline_at);
    parts.unshift(intl.formatMessage({ id: "moderation.row_ordered" }, { due }));
  }
  if (summary.categories.length > 0) {
    const categories = intl.formatList(summary.categories.map((name) => word(t, "category", name)));
    parts.push(intl.formatMessage({ id: "moderation.row_categories" }, { categories }));
  }
  return parts.join(" ");
}

/**
 * The `state` the hub names of a post or a story, or `held` for one that a
 * match with a list of known pictures withholds before anybody decided.
 */
export function heldOr<S extends string | null>(view: CaseView, state: S): S | "held" {
  const matched = view.decision == null && (view.known_images?.length ?? 0) > 0;
  return matched && state === "withheld" ? "held" : state;
}

/** How long is left until `deadline`, or how long it has passed, in whole minutes at `now`, all in Unix seconds. */
export function timeLeft(intl: IntlShape, deadline: number, now: number): string {
  const passed = now >= deadline;
  const total = Math.floor(Math.abs(deadline - now) / 60);
  const days = Math.floor(total / 1440);
  const hours = Math.floor((total % 1440) / 60);
  return intl.formatMessage(
    { id: passed ? "order.time_passed" : "order.time_left" },
    { days, hours, minutes: total % 60 },
  );
}

/** Who else opened the case lately, or `null` when nobody did or the case holds nothing left to decide. */
export function otherReader(view: CaseView): components["schemas"]["OtherRead"] | null {
  const open = !closed(view) || view.complaints.some(({ decision }) => decision == null);
  return open ? (view.read_by_other ?? null) : null;
}

/**
 * The message for a closed-set value of the hub, such as a category, as
 * `prefix.value`, or `null` for a value this version does not know. The
 * value is taken as a string, since a newer hub can send a value this
 * version has no word for.
 */
export function wordFor(
  prefix: "category" | "ground" | "not_followed" | "outcome" | "reason",
  value: string,
): AdminMessageId | null {
  const id = `${prefix}.${value}`;
  return isMessageId(id) ? id : null;
}

/** A closed-set value in words, or the value itself, shown as text, for one this version does not know. */
export function word(
  t: (id: AdminMessageId) => string,
  prefix: "category" | "ground" | "not_followed" | "outcome" | "reason",
  value: string,
): string {
  const id = wordFor(prefix, value);
  return id === null ? plain(value) : t(id);
}

export function isMessageId(id: string): id is AdminMessageId {
  return Object.hasOwn(ADMIN_MESSAGES.en, id);
}

/**
 * The sentence that stands in place of the post, or `null` when the post
 * verified and shows. Only a staff read, which gives a `state`, tells a
 * deleted post from a withheld one.
 */
export function postNotice(read: PostRead, state: string | null): AdminMessageId | Refusal | null {
  switch (read.kind) {
    case "verified":
      return null;
    case "not_found":
      return state === null ? "case.post_not_found" : "case.post_absent";
    case "unverified":
      return "case.post_unverified";
    case "failed":
      return refusalOf(read.error);
  }
}

/**
 * What the page shows of the reported comment, from the hub's staff read
 * of it: its text with the hub's state, or why it shows none. The state is
 * read as a string, see `wordFor`: a later hub may add states.
 */
export type CommentShown =
  | {
      readonly kind: "text";
      readonly comment: PublishedComment;
      readonly state: string;
      readonly reason: string | null;
    }
  | { readonly kind: "gone" }
  | { readonly kind: "unverified" }
  | { readonly kind: "failed"; readonly refusal: Refusal };

export function commentShown(read: CaseCommentRead): CommentShown {
  if (!read.ok) return { kind: "failed", refusal: refusalOf(read.error) };
  const state: string = read.state;
  if (state === "gone") return { kind: "gone" };
  return read.comment === null
    ? { kind: "unverified" }
    : { kind: "text", comment: read.comment, state, reason: read.reason };
}

/** The sentence the page shows with the comment's text, or in its place. */
export function commentSentence(
  shown: CommentShown,
): readonly [AdminMessageId | Refusal, Record<string, string>] {
  switch (shown.kind) {
    case "text":
      return ["case.comment_state", { state: shown.state }];
    case "gone":
      return ["case.comment_absent", {}];
    case "unverified":
      return ["case.comment_unverified", {}];
    case "failed":
      return [shown.refusal, {}];
  }
}

/**
 * The sentence, with its values, that the appeal can no longer publish the
 * comment, or `null` when it can, when its state is not known, and while the
 * read runs.
 */
export function appealCommentNotice(
  shown: CommentShown | null,
): readonly [AdminMessageId, { readonly state: string }] | null {
  const state = shown?.kind === "text" ? shown.state : shown?.kind === "gone" ? "gone" : null;
  switch (state) {
    case null:
    case "held":
    case "rephrase":
    case "unreviewable":
      return null;
    default:
      return ["case.appeal_comment_notice", { state }];
  }
}

/**
 * What the page shows of the reported story, from the hub's staff read of
 * it: the story with the hub's state, or why it shows none.
 */
export type StoryShown =
  | {
      readonly kind: "story";
      readonly story: VerifiedStory;
      /** Read as a string, as a comment's. */
      readonly state: string;
      readonly markedAsAd: boolean;
      /** The organisation that paid for it, by id. */
      readonly paidBy?: string;
      readonly delisted: readonly string[];
      readonly recordings: CasePostRead["recordings"];
    }
  | { readonly kind: "gone" }
  | { readonly kind: "unverified" }
  | { readonly kind: "failed"; readonly refusal: Refusal };

export function storyShown(read: CaseStoryRead): StoryShown {
  if (!read.ok) return { kind: "failed", refusal: refusalOf(read.error) };
  const { state, story, ...beside } = read;
  if (state === "gone") return { kind: "gone" };
  if (story !== null) return { kind: "story", story, state, ...beside };
  return { kind: "unverified" };
}

/** The sentence the page shows with the story, or in its place. */
export function storySentence(
  shown: StoryShown,
): readonly [AdminMessageId | Refusal, Record<string, string>] {
  switch (shown.kind) {
    case "story":
      return ["case.story_state", { state: shown.state }];
    case "gone":
      return ["case.story_absent", {}];
    case "unverified":
      return ["case.story_unverified", {}];
    case "failed":
      return [shown.refusal, {}];
  }
}

/** The picture of the page a case is about: at the report and now, by content id. */
export type Pictures = components["schemas"]["CasePictures"];
/** The words of a profile, as the hub's staff read gives them, with the content id of its picture. */
export type ProfileWords = components["schemas"]["CaseProfileWords"] & {
  readonly picture?: string | null | undefined;
};
export type ProfileField = components["schemas"]["ProfileField"];

/** The parts of a profile, in the hub's order. */
export const PROFILE_FIELDS = [
  "handle",
  "display_name",
  "bio",
  "goal",
  "links",
  "title",
  "legal_notice",
  "picture",
] as const satisfies readonly ProfileField[];

/** The label of each part of a profile. */
export const FIELD_LABELS = {
  handle: "case.profile_handle",
  display_name: "case.profile_name",
  bio: "case.profile_bio",
  goal: "case.profile_goal",
  links: "case.profile_links",
  title: "case.profile_title",
  legal_notice: "case.profile_legal_notice",
  picture: "case.picture",
} as const satisfies Record<ProfileField, AdminMessageId>;

/** What the messages about `fields` of a profile take: their labels, and whether the handle is one. */
export function fieldValues(
  t: (id: AdminMessageId) => string,
  fields: readonly ProfileField[],
): { readonly fields: string; readonly handle: "yes" | "no" } {
  return {
    fields: fields.map((field) => t(FIELD_LABELS[field])).join(", "),
    handle: fields.includes("handle") ? "yes" : "no",
  };
}

/**
 * What a removal of `kind` that names `fields` is called in the messages: the
 * page of an organisation or a project can lose its picture alone.
 */
export function removedKind(kind: Kind, fields: readonly ProfileField[] = []): Kind | "picture" {
  return kind !== "profile" && fields.includes("picture") ? "picture" : kind;
}

/**
 * What the page shows of the reported profile, from the hub's staff read
 * of it: the words the case is about, never replaced by what the profile says
 * now, or why it shows none.
 */
export type ProfileShown =
  | {
      readonly kind: "profile";
      readonly reported: ProfileWords;
      /** What the profile says now, `null` when there is none. */
      readonly now: ProfileWords | null;
      /** The parts of `now` that a removal hides from everyone but the owner. */
      readonly withheld: readonly ProfileField[];
      /** Read as a string, as a comment's. */
      readonly state: string;
    }
  /** The hub deleted the account, and the reported words with it. */
  | { readonly kind: "gone" }
  | { readonly kind: "failed"; readonly refusal: Refusal };

export function profileShown(read: Awaited<ReturnType<StaffClient["caseProfile"]>>): ProfileShown {
  if (!read.ok) return { kind: "failed", refusal: refusalOf(read.error) };
  const { state, now, withheld_fields, pictures } = read.data;
  if (read.data.reported == null) return { kind: "gone" };
  const reported = { ...read.data.reported, picture: pictures.reported };
  return {
    kind: "profile",
    reported,
    now: now == null ? null : { ...now, picture: pictures.now },
    withheld: withheld_fields,
    state,
  };
}

type ReportedWords = Extract<ProfileShown, { readonly kind: "profile" }>;

/** Whether the profile says other words now in `field`, which a removal then does not hide. */
export function saysOther({ now, reported }: ReportedWords, field: ProfileField): boolean {
  return now !== null && (now[field] ?? null) !== (reported[field] ?? null);
}

/**
 * What the profile says now when others read something else in it than the
 * reported words. A part that a removal hides does not count: nobody reads it.
 */
export function changedOf(shown: ReportedWords): ProfileWords | null {
  const changed = PROFILE_FIELDS.some(
    (field) => saysOther(shown, field) && !shown.withheld.includes(field),
  );
  return changed ? shown.now : null;
}

/** The sentence the page shows with the profile's words, or in their place. */
export function profileSentence(
  shown: ProfileShown,
): readonly [AdminMessageId | Refusal, Record<string, string>] {
  switch (shown.kind) {
    case "profile":
      return ["case.profile_state", { state: shown.state }];
    case "gone":
      return ["case.profile_absent", {}];
    case "failed":
      return [shown.refusal, {}];
  }
}

/** A reported message, as the hub's staff read gives it. */
export type CaseMessage = components["schemas"]["CaseMessage"];

/** What the page shows of the reported messages, from the hub's staff read of them, or why it shows none. */
export type MessagesShown =
  | { readonly kind: "messages"; readonly messages: readonly CaseMessage[] }
  /** The hub holds them no more. */
  | { readonly kind: "gone" }
  | { readonly kind: "failed"; readonly refusal: Refusal };

export function messagesShown(
  read: Awaited<ReturnType<StaffClient["caseMessages"]>>,
): MessagesShown {
  if (!read.ok) return { kind: "failed", refusal: refusalOf(read.error) };
  const { messages } = read.data;
  return messages.length === 0 ? { kind: "gone" } : { kind: "messages", messages };
}

/** How many of the messages of `shown` have a photo. */
export function photosOf(shown: MessagesShown | null): number {
  return shown?.kind === "messages"
    ? shown.messages.filter(({ photo }) => photo != null).length
    : 0;
}

/** The numbers of the messages at `places`, which count from 0, as the page numbers them. */
export function numbersOf(places: readonly number[]): {
  readonly count: number;
  readonly numbers: string;
} {
  return { count: places.length, numbers: places.map((place) => place + 1).join(", ") };
}

/** Whether nobody can be warned for the messages of `content`: the hub holds them no more, or the read failed. */
export function lacksMessages(content: Shown): boolean {
  return content.kind === "messages" && content.shown !== null && content.shown.kind !== "messages";
}

/**
 * The hint under reasons that `reader` reads about content of `kind`. Who was
 * warned for messages must not learn from them who reported.
 */
export function reasonsHintOf(kind: Kind | null, reader: "author" | "reporter"): AdminMessageId {
  return kind === "messages" && reader === "author"
    ? "decide.explanation_hint_warned"
    : "decide.explanation_hint";
}

/**
 * The sentence, with its values, on what the message at `place` answers, or
 * `null` for one that answers none.
 */
export function answersOf(
  messages: readonly CaseMessage[],
  place: number,
): readonly [AdminMessageId, Record<string, number>] | null {
  const message = messages[place];
  if (message === undefined) return null;
  if (message.replies_to_other) return ["case.message_answers_other", {}];
  if (message.replies_to_story) return ["case.message_answers_story", {}];
  if (message.replies_to == null) return null;
  const named = messages.findIndex(
    ({ message_id }, at) => at !== place && message_id === message.replies_to,
  );
  if (named === -1) return ["case.message_answers_missing", {}];
  return ["case.message_answers", { number: named + 1 }];
}

/** What has a page of words that its owners write and nobody signs. */
export type PageKind = "organisation" | "project";

/** The words of the page of an organisation or a project, as the hub's staff read gives them. */
export type PageWords = components["schemas"]["PageWords"];

/**
 * What this page shows of the reported organisation or project, from the
 * hub's staff read of it: the words the case is about, which the hub keeps
 * with the case also once either is gone, or why it shows none.
 */
export type PageShown =
  | {
      readonly kind: "page";
      readonly reported: PageWords;
      /** What the page says now when that differs from `reported`, else `null`. */
      readonly changed: PageWords | null;
      readonly pictures: Pictures;
      /** Read as a string, as a comment's. */
      readonly state: string;
    }
  | { readonly kind: "failed"; readonly refusal: Refusal };

export function pageShown(
  read: Awaited<ReturnType<StaffClient["caseOrganisation" | "caseProject"]>>,
): PageShown {
  if (!read.ok) return { kind: "failed", refusal: refusalOf(read.error) };
  const { state, reported } = read.data;
  // The hub always sends the words. An answer without them is no read.
  if (reported == null) return { kind: "failed", refusal: "refusal.other" };
  const now = read.data.now ?? null;
  const said = (words: PageWords) => JSON.stringify(pageRows("organisation", words));
  const changed = now !== null && said(now) !== said(reported) ? now : null;
  return { kind: "page", reported, changed, pictures: read.data.pictures, state };
}

/** Each part of the page of a `kind` under its label, or the sentence that it has none, with `null`. */
export function pageRows(
  kind: PageKind,
  words: PageWords,
): readonly (readonly [AdminMessageId, string | null])[] {
  const { name, description, website, legal_notice: notice } = words;
  const links = words.links ?? [];
  const { purpose = "", entries = [] } = words.fund ?? {};
  // An entry that was taken back has no words to judge.
  const spent = entries.flatMap((entry) =>
    entry.words == null ? [] : [`${entry.spent_on}: ${entry.words}`],
  );
  const both: readonly (readonly [AdminMessageId, string | null])[] = [
    ["case.organisation_name", name],
    description === ""
      ? ["case.organisation_no_description", null]
      : ["case.organisation_description", description],
    ...(links.length === 0 ? [] : ([["case.profile_links", links.join("\n")]] as const)),
    ...(words.goal == null ? [] : ([["case.profile_goal", words.goal]] as const)),
    ...(purpose === "" ? [] : ([["case.project_fund", purpose]] as const)),
    ...(spent.length === 0 ? [] : ([["case.project_spent", spent.join("\n")]] as const)),
  ];
  // A project has neither a website nor a legal notice.
  if (kind === "project") return both;
  return [
    ...both,
    website == null
      ? ["case.organisation_no_website", null]
      : ["case.organisation_website", website],
    ...(notice == null
      ? ([["case.organisation_no_notice", null]] as const)
      : ([
          ["case.organisation_entity", notice.entity],
          ["case.organisation_address", notice.address],
          ["case.organisation_contact", notice.contact],
        ] as const)),
  ];
}

/** The words of one side of a request to work together, as the hub's staff read gives them. */
export type RequestWords = components["schemas"]["RequestWords"];

/**
 * What this page shows of the reported words in a request to work together,
 * or why it shows none. `gone` when the hub deleted the account that wrote
 * them.
 */
export type RequestShown =
  | {
      readonly kind: "request";
      readonly reported: RequestWords;
      /** Whether the same side wrote newer terms since. */
      readonly newer: boolean;
      /** Read as a string, as a comment's. */
      readonly state: string;
    }
  | { readonly kind: "gone" }
  | { readonly kind: "failed"; readonly refusal: Refusal };

export function requestShown(read: Awaited<ReturnType<StaffClient["caseRequest"]>>): RequestShown {
  if (!read.ok) return { kind: "failed", refusal: refusalOf(read.error) };
  const { state, reported, has_newer_terms: newer } = read.data;
  return reported == null ? { kind: "gone" } : { kind: "request", reported, newer, state };
}

/** A text under its label, with the number of its version or of its part in the label. */
type RequestRow = readonly [
  AdminMessageId,
  { readonly number?: number; readonly place?: number },
  string,
];

/** Every text of `words` that is not empty, under its label. */
export function requestRows(words: RequestWords): readonly RequestRow[] {
  const { title, brief, terms, drafts = [], answers = [] } = words;
  const rows: RequestRow[] = [
    ["case.request_title", {}, title],
    ["case.request_brief", {}, brief],
  ];
  if (terms != null) {
    rows.push(
      ["case.request_terms_title", { number: terms.number }, terms.title],
      ["case.request_agreed", {}, terms.agreed],
      ...terms.parts.map((text, at) => ["case.request_part", { place: at + 1 }, text] as const),
      ["case.request_note", {}, terms.note],
    );
  }
  rows.push(
    ...drafts.map((text, at) => ["case.request_draft", { place: at + 1 }, text] as const),
    ...answers.map((text, at) => ["case.request_answer", { place: at + 1 }, text] as const),
  );
  return rows.filter(([, , text]) => text !== "");
}

/**
 * What a case names and what this page shows of it, as the forms need it.
 * `read` and `shown` are `null` while the read runs, and `seen` counts the
 * images that showed in this visit of the case, `played` the videos and
 * recordings that played.
 */
export type Shown =
  | {
      readonly kind: "post";
      readonly read: PostRead | null;
      /** The topic a decision can take off it, for a post with one. */
      readonly topic?: string | undefined;
      /** The place a decision can take off it, for a post about one. */
      readonly area?: AreaView | undefined;
      /** Set where it has the mark of an advertisement already. */
      readonly markedAsAd?: true | undefined;
      readonly seen: number;
      readonly played: number;
    }
  | { readonly kind: "comment"; readonly shown: CommentShown | null }
  | {
      readonly kind: "story";
      readonly shown: StoryShown | null;
      readonly seen: number;
      readonly played: number;
    }
  | { readonly kind: "profile"; readonly shown: ProfileShown | null }
  | { readonly kind: PageKind; readonly shown: PageShown | null }
  | { readonly kind: "request"; readonly shown: RequestShown | null }
  | { readonly kind: "messages"; readonly shown: MessagesShown | null; readonly seen: number };

export type AreaView = components["schemas"]["AreaView"];

/** The name of a place a post is about, in the language the page shows. */
export const areaName = ({ name }: AreaView, locale: string) =>
  locale === "de" ? name.de : name.en;

/** Whether the case's decision no longer holds: a complaint reversed it, staff took it back, or the order it rested on ended. */
export function reversedOf(view: CaseView): boolean {
  return (
    view.decision?.fell_at != null ||
    view.decision?.taken_back != null ||
    view.complaints.some((complaint) => complaint.decision?.outcome === "reversed")
  );
}

/**
 * What a decision did beyond what the moderator gave, on content of
 * `kind`: whether its pictures are those that a list knows, and until when at
 * the latest the author reads nothing of it; for no action, that a complaint reversed it with a removal
 * (`reversed`), and why an order was not followed; for a topic or a place taken off,
 * which, by its name in `locale`, and that the post stays or that a complaint reversed it; for the mark of an advertisement the same; for a warning, the messages it is
 * about, or that a complaint reversed it; for a removal, that it withholds the content, or that a
 * complaint reversed it; for both, that it orders the media delisted,
 * which a reversal leaves; in place of a complaint, that the order ended on
 * which it rested, and that staff took it back; or, for a removal of content already gone
 * (`withheld` false), that it withheld and delisted nothing, whatever it
 * chose. Then that it is terrorist content. Last, until when it suspended the author, or that it closed their
 * account and why, and that a reversal or a moderator ended that.
 */
export function decisionNotes(
  t: (id: AdminMessageId) => string,
  decision: Decision,
  reversed: boolean,
  kind: Kind,
  locale: string,
): readonly (readonly [AdminMessageId, Record<string, string | number>])[] {
  const outcome = outcomeOf(decision);
  const by = decision.taken_back == null ? "complaint" : "staff";
  const notes: [AdminMessageId, Record<string, string | number>][] = [];
  if (decision.matched != null)
    notes.push([decision.matched ? "case.matched" : "case.not_matched", {}]);
  if (decision.untold_until != null)
    notes.push([
      decision.silent ? "case.silent" : "case.untold",
      { until: decision.untold_until * 1000 },
    ]);
  if (outcome === "no_action") {
    if (reversed) notes.push(["case.reversed_no_action", { kind }]);
    const reason = decision.not_followed ?? null;
    if (reason !== null)
      notes.push(["case.not_followed", { reason: word(t, "not_followed", reason) }]);
    return notes;
  }
  if (outcome === "topic_removed") {
    const id = reversed ? "case.topic_reversed" : "case.topic_removed";
    return [[id, { topic: decision.topic ?? "", by }]];
  }
  if (outcome === "area_removed") {
    const area = decision.area == null ? "" : areaName(decision.area, locale);
    return [[reversed ? "case.area_reversed" : "case.area_removed", { area, by }]];
  }
  if (outcome === "marked_as_ad") {
    return [[reversed ? "case.mark_reversed" : "case.marked_as_ad", { kind, by }]];
  }
  if (outcome !== "removed" && outcome !== "warned") return [];
  const basis = decision.account_closed ?? null;
  const of = removedKind(kind, decision.fields);
  if (outcome === "warned") {
    const warned = numbersOf(decision.messages ?? []);
    notes.push(reversed ? ["case.reversed", { kind, by }] : ["case.warned", warned]);
  } else if (!decision.withheld) {
    notes.push(["case.not_withheld", { kind: of, delist: decision.delist_media ? "yes" : "no" }]);
    if (decision.fell_at != null) notes.push(["case.fell", {}]);
  } else if (decision.fell_at != null) {
    notes.push(["case.fell", {}]);
  } else {
    const closed = basis === null ? "no" : "yes";
    const hidden = fieldValues(t, decision.withheld_fields ?? []);
    notes.push([reversed ? "case.reversed" : "case.withheld", { kind: of, ...hidden, closed, by }]);
  }
  if (decision.delist_media && (decision.withheld || outcome === "warned"))
    notes.push(["case.delist_media", { kind }]);
  if (decision.terrorist) notes.push(["case.terrorist", {}]);
  const kept = decision.fields?.filter((field) => !decision.withheld_fields?.includes(field)) ?? [];
  if (kept.length > 0 && of !== "picture") notes.push(["case.fields_kept", fieldValues(t, kept)]);
  if (decision.suspended_until != null) {
    const until = decision.suspended_until * 1000;
    const end = decision.suspension_end;
    if (end != null)
      notes.push(["case.suspension_ended", { kind, until, ended: end.ended_at * 1000 }]);
    else notes.push([reversed ? "case.suspension_reversed" : "case.suspended", { kind, until }]);
    const count = decision.counted_removals ?? null;
    if (!reversed)
      notes.push(
        count === null ? ["case.prior_warning", {}] : ["case.counted_removals", { count }],
      );
  }
  if (basis !== null)
    notes.push([reversed ? "case.closing_reversed" : "case.account_closed", { kind, basis }]);
  return notes;
}

/** Whether the decision's suspension runs at `now`, in seconds, as far as the case tells. */
export function suspensionRuns(view: CaseView, now: number): boolean {
  const { suspended_until: until, suspension_end: end } = view.decision ?? {};
  return until != null && until > now && end == null && !reversedOf(view);
}

function outcomeOf(decision: Decision | null): string | null {
  return decision === null ? null : decision.outcome;
}

/**
 * What the case screen shows of a verified post's blocks: its texts in
 * order, how many images it has, its videos and recordings with their
 * places, and how many parts this version cannot show. Every block is in
 * one of the four, so a moderator is told of
 * each part they do not see.
 */
export function postParts(blocks: readonly PostBlock[]): {
  readonly texts: readonly string[];
  readonly images: number;
  readonly recordings: readonly { readonly block: PostBlock; readonly place: number }[];
  readonly unsupported: number;
} {
  const texts = blocks.flatMap((block) =>
    block.kind === "text" && block.text !== null ? [block.text] : [],
  );
  const images = blocks.filter((block) => block.kind === "image").length;
  const recordings = blocks.flatMap((block, place) =>
    block.kind === "video" || block.kind === "audio" ? [{ block, place }] : [],
  );
  const unsupported = blocks.length - texts.length - images - recordings.length;
  return { texts, images, recordings, unsupported };
}

/**
 * Characters that do not show and can hide or reorder the text around
 * them: controls, format characters (the bidirectional marks, embeddings,
 * overrides and isolates, zero-width spaces, the soft hyphen, tag
 * characters) and the line and paragraph separators. Tab and line feed
 * are kept as they are, and so are the zero-width joiner and non-joiner,
 * which emoji and several scripts need to be read at all.
 */
const HIDDEN = /[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu;
const KEPT = new Set(["\t", "\n", "\u200C", "\u200D"]);

/**
 * `text` from a report or a post, made safe to show as plain text: each
 * hidden character becomes a visible `[U+XXXX]`, so a moderator sees it is
 * there and it cannot turn the text, or the app's words beside it, around.
 */
export function plain(text: string): string {
  return text.replace(HIDDEN, (char) =>
    KEPT.has(char)
      ? char
      : `[U+${(char.codePointAt(0) ?? 0).toString(16).toUpperCase().padStart(4, "0")}]`,
  );
}
