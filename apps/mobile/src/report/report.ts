// A report of a post, of a comment under a post, of a story, of a profile, of
// an organisation, of a project, of a request to work together or of messages
// (moderation protocol section 1): what the form holds, the body it sends, and what the
// hub's answer makes of the form.

import type { components } from "@whitespace/api-client";
import type { MessageId } from "@whitespace/i18n";
import { complaintRoomOf } from "../compose/rules";
import type { AccountApi, NewReport, Outcome, ReportReceipt } from "../session/controller";
import type { Problem, ReportField } from "../session/problems";
import { storesFor } from "../state/accountStores";

export type Category = components["schemas"]["ReportCategory"];
export type Ground = components["schemas"]["Ground"];

/**
 * The words for each category, in the protocol's order. A category the hub
 * adds fails the type check here once the API client is generated again.
 */
export const CATEGORIES: Readonly<Record<Category, MessageId>> = {
  violence_or_threat: "report.category.violence_or_threat",
  harassment: "report.category.harassment",
  hate: "report.category.hate",
  sexual_content: "report.category.sexual_content",
  child_sexual_abuse: "report.category.child_sexual_abuse",
  self_harm: "report.category.self_harm",
  fraud: "report.category.fraud",
  intellectual_property: "report.category.intellectual_property",
  privacy: "report.category.privacy",
  spam: "report.category.spam",
  unlabelled_ad: "report.category.unlabelled_ad",
  other: "report.category.other",
};

export function isCategory(value: string): value is Category {
  return Object.hasOwn(CATEGORIES, value);
}

/**
 * What a report is about: a post, a comment, which the hub names together
 * with the post it stands under, a story, a profile, an organisation, a
 * project, what the other side wrote in a request to work together, or
 * messages of one conversation that `account` sent. Both are null until the
 * person chose some, and the `conversation` also where nobody chooses.
 */
export type Subject =
  | { readonly kind: "post"; readonly post: string }
  | { readonly kind: "comment"; readonly post: string; readonly comment: string }
  | { readonly kind: "story"; readonly story: string }
  | { readonly kind: "profile"; readonly account: string }
  | { readonly kind: "organisation"; readonly organisation: string }
  | { readonly kind: "project"; readonly project: string }
  | { readonly kind: "request"; readonly request: string }
  | {
      readonly kind: "messages";
      readonly account: string | null;
      readonly conversation: string | null;
    };

/**
 * The sentences of the form that name what it reports. `notice` says what a
 * report of this kind gives away or leaves undone, before the person sends it.
 */
export const SUBJECT_WORDS: Readonly<
  Record<
    Subject["kind"],
    Readonly<Record<"title" | "intro" | "repeat" | "gone", MessageId> & { notice?: MessageId }>
  >
> = {
  post: {
    title: "report.title",
    intro: "report.intro",
    repeat: "report.repeat",
    gone: "report.gone",
  },
  comment: {
    title: "report.commentTitle",
    intro: "report.commentIntro",
    repeat: "report.commentRepeat",
    gone: "report.commentGone",
  },
  story: {
    title: "report.storyTitle",
    intro: "report.storyIntro",
    repeat: "report.storyRepeat",
    gone: "report.storyGone",
  },
  profile: {
    title: "report.profileTitle",
    intro: "report.profileIntro",
    repeat: "report.profileRepeat",
    gone: "report.profileGone",
  },
  organisation: {
    title: "report.organisationTitle",
    intro: "report.organisationIntro",
    repeat: "report.organisationRepeat",
    gone: "report.organisationGone",
  },
  project: {
    title: "report.projectTitle",
    intro: "report.projectIntro",
    repeat: "report.organisationRepeat",
    gone: "report.organisationGone",
  },
  request: {
    title: "report.requestTitle",
    intro: "report.requestIntro",
    notice: "report.requestNotice",
    repeat: "report.requestRepeat",
    gone: "report.requestGone",
  },
  messages: {
    title: "report.messagesTitle",
    intro: "report.messagesIntro",
    repeat: "report.messagesRepeat",
    gone: "report.messagesGone",
  },
};

/** The words for a request that an organisation reports, which reports nothing else. */
export const VOICE_WORDS = {
  ...SUBJECT_WORDS.request,
  notice: "report.voice.notice",
  repeat: "report.voice.repeat",
} as const satisfies Record<string, MessageId>;

/** The categories in the order the form offers them, the protocol's. */
const CATEGORY_ORDER: readonly Category[] = Object.keys(CATEGORIES).filter(isCategory);

/** The categories the form offers for `subject`: only a post and a story can lack their author's label. */
export const categoriesFor = ({ kind }: Subject): readonly Category[] =>
  kind === "post" || kind === "story"
    ? CATEGORY_ORDER
    : CATEGORY_ORDER.filter((category) => category !== "unlabelled_ad");

/** What the person entered, as typed. It lives in memory only. */
export type ReportDraft = {
  readonly category: Category | null;
  readonly ground: Ground | null;
  readonly explanation: string;
  /** Ticked by the person, and by nothing else. */
  readonly goodFaith: boolean;
  readonly name: string;
  readonly email: string;
};

export const EMPTY_DRAFT: ReportDraft = {
  category: null,
  ground: null,
  explanation: "",
  goodFaith: false,
  name: "",
  email: "",
};

export type KeptReport = {
  readonly read: () => ReportDraft | undefined;
  readonly write: (draft: ReportDraft) => void;
};

/**
 * Where the report of what `name` says waits until the person comes back.
 * They tick good faith again, for words they may not have looked at since.
 */
export function keptReport(api: AccountApi, name: string): KeptReport {
  const { reportDrafts } = storesFor(api);
  return {
    read: () => {
      const draft = reportDrafts.get(name);
      return draft && { ...draft, goodFaith: false };
    },
    write: (draft) => {
      if (draft === EMPTY_DRAFT) reportDrafts.delete(name);
      else reportDrafts.set(name, draft);
    },
  };
}

/**
 * `draft` after the person changed `patch`. The statement of good faith
 * was given for one category and ground, so a change of either takes the
 * tick away and the person gives it again.
 */
export function changed(draft: ReportDraft, patch: Partial<ReportDraft>): ReportDraft {
  const next = { ...draft, ...patch };
  const same = next.category === draft.category && next.ground === draft.ground;
  return same ? next : { ...next, goodFaith: false };
}

/**
 * Whether the report asks for the reporter's name and email address: a
 * notice of illegal content, outside the category `child_sexual_abuse`,
 * which a person may report without giving their name.
 */
export function asksIdentity(draft: Pick<ReportDraft, "category" | "ground">): boolean {
  return draft.ground === "illegal" && draft.category !== "child_sexual_abuse";
}

/**
 * What the report of `subject` still needs, the first in the order of the form, or null
 * once it can go. Reasons over the limit count as missing, for the button
 * stays off for them too.
 */
export function missingIn(
  subject: Subject,
  draft: ReportDraft,
): "category" | "ground" | ReportField | null {
  if (subject.kind === "messages" && subject.conversation === null) return "messages";
  if (draft.category === null) return "category";
  if (draft.ground === null) return "ground";
  const room = complaintRoomOf(draft.explanation).kind;
  if (room === "empty" || room === "over") return "explanation";
  if (draft.ground === "guideline") return null;
  if (!draft.goodFaith) return "good_faith";
  if (!asksIdentity(draft)) return null;
  if (draft.name.trim() === "") return "name";
  return draft.email.trim() === "" ? "email" : null;
}

/**
 * The body the form sends for `subject`, or null while the draft lacks
 * something the report needs. A member that does not apply is left out:
 * the hub refuses it, and it would be personal data the hub has no use for.
 * `good_faith` is sent only as the person's tick. The messages themselves are
 * not in it: who sends the report adds them.
 */
export function reportBody(subject: Subject, draft: ReportDraft): NewReport | null {
  const { category, ground, explanation } = draft;
  if (category === null || ground === null || missingIn(subject, draft) !== null) return null;
  const report = {
    ...(subject.kind === "story" && { story_id: subject.story }),
    ...(subject.kind === "profile" && { account: subject.account }),
    ...(subject.kind === "organisation" && { organisation_id: subject.organisation }),
    ...(subject.kind === "project" && { project_id: subject.project }),
    ...(subject.kind === "request" && { collaboration_request_id: subject.request }),
    ...(subject.kind === "messages" && {
      account: subject.account,
      group_id: subject.conversation,
    }),
    ...("post" in subject && { post_id: subject.post }),
    ...(subject.kind === "comment" && { comment_id: subject.comment }),
    category,
    ground,
    explanation,
  };
  if (ground === "guideline") return report;
  if (!asksIdentity(draft)) return { ...report, good_faith: true };
  // The hub takes no white space around an email address; the name keeps none either.
  return { ...report, good_faith: true, name: draft.name.trim(), email: draft.email.trim() };
}

/** A code in groups of four, as a person copies it; the page that reads it takes both forms. */
export const grouped = (code: string) => code.replace(/(.{4})(?=.)/g, "$1 ");

/** Where the form stands. */
export type ReportForm =
  /** Taking input, with the last refusal or lost answer, if any. */
  | { readonly kind: "open"; readonly problem: Problem | null }
  | { readonly kind: "sending" }
  /** The hub holds the report: the confirmation takes the form's place. */
  | { readonly kind: "received"; readonly receipt: ReportReceipt }
  /**
   * The content is no longer there for everyone to see: nothing is left to
   * report.
   */
  | { readonly kind: "gone" };

const GONE: readonly Problem["kind"][] = [
  "post_gone",
  "comment_gone",
  "story_gone",
  "profile_gone",
  "organisation_gone",
  "project_gone",
  "request_gone",
  "conversation_gone",
];

/** What the hub's answer to the report makes of the form. */
export function formAfter(answer: Outcome<ReportReceipt>): ReportForm {
  if (answer.ok) return { kind: "received", receipt: answer.value };
  const { kind } = answer.problem;
  if (GONE.includes(kind)) return { kind: "gone" };
  return { kind: "open", problem: answer.problem };
}
