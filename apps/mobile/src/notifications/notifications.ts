// The account's notifications (notifications README): each a pointer to
// what happened, which the app says in one sentence and links to where the
// person reads it.

import type { MessageId } from "@whitespace/i18n";
import type { Href } from "expo-router";
import type { IntlShape } from "react-intl";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import {
  partsPath,
  REQUESTS_PATH,
  requestsPath,
  termsHref,
  threadHref,
} from "../collaborations/routes";
import { OWN_COLLECTIONS_PATH, organisationCollectionsHref } from "../collections/routes";
import type { RoleWords } from "../members/roles";
import { MESSAGES_OFFERED } from "../messages/offered";
import {
  GIVEN_PATH,
  MONTHLY_PATH,
  organisationMoneyHref,
  organisationSupportHref,
  projectSharesHref,
  RECEIVE_PATH,
  RECEIVED_PATH,
} from "../money/routes";
import { ROLES as ORGANISATION_ROLES } from "../organisations/api";
import { ROLE_WORDS as ORGANISATION_ROLE_WORDS } from "../organisations/roles";
import {
  ORGANISATIONS_PATH,
  organisationDecisionsHref,
  organisationDevicesHref,
  organisationHref,
  organisationKeyHref,
  organisationPageHref,
  organisationProjectsHref,
  organisationReportsHref,
} from "../organisations/routes";
import { commentsHref, postPagesHref, storiesHref } from "../people/routes";
import { ROLES as PROJECT_ROLES } from "../projects/api";
import { ROLE_WORDS as PROJECT_ROLE_WORDS } from "../projects/roles";
import { PROJECTS_PATH, projectHref } from "../projects/routes";
import type { AccountApi, Notification, Outcome, Post } from "../session/controller";
import { type Byline, inBatches } from "../state/accountStores";
import type { Page } from "../state/pagedList";
import type { ComplaintState } from "../statements/lodgeComplaint";
import { onlyKnownMembers } from "../statements/sentences";

export type NotificationEntry = {
  /** The notification's id, as a string for the list. */
  readonly id: string;
  readonly notification: Notification;
  /** The account that follows now, if that is what the notification says. */
  readonly follower?: { readonly account: string; readonly byline: Byline };
  /** The own post that others commented on, if the app could read it. */
  readonly post?: Extract<Post, { kind: "text" }>;
  /** The sentence about what was decided on the own complaint, if the app could read it. */
  readonly complaint?: MessageId;
};

/** How many own posts are read at once for one page. */
const POSTS_AT_ONCE = 4;

/** The account a notification names, whose block takes it off the list. */
export const followerOf = (entry: NotificationEntry): string | null =>
  entry.follower?.account ?? null;

/**
 * Reads one page of notifications with the names of the followers, the
 * posts that others commented on and the outcomes of the complaints, and tells `shown` the highest id of a first page, or null if it is empty.
 * With `organisation`, those of the organisation.
 */
export async function readNotificationsPage(
  api: AccountApi,
  cursor: string | null,
  bylinesOf: (accounts: readonly string[]) => Promise<ReadonlyMap<string, Byline>>,
  shown: (id: number | null) => void,
  organisation?: string,
): Promise<Outcome<Page<NotificationEntry>>> {
  const answer = await api.readNotifications({ cursor, newerThan: null }, organisation);
  if (!answer.ok) return answer;
  const { notifications, nextCursor } = answer.value;
  const bylines = await bylinesOf(notifications.flatMap((entry) => followerIn(entry) ?? []));
  const posts = new Map<string, Post>();
  const commented = notifications.flatMap((entry) => commentedIn(entry) ?? []);
  await inBatches(commented, POSTS_AT_ONCE, async (id) => {
    const read = await api.readPost(id, new AbortController().signal);
    if (read.ok) posts.set(id, read.value);
  });
  const complained = notifications.some((entry) => complaintIn(entry) !== null);
  const complaints = complained ? await readComplaints(api, organisation) : null;
  // Newest first: the first of a first page is the highest id.
  if (cursor === null) shown(notifications[0]?.id ?? null);
  const items = notifications.map((notification): NotificationEntry => {
    const entry = { id: String(notification.id), notification };
    const post = posts.get(commentedIn(notification) ?? "");
    if (post?.kind === "text") return { ...entry, post };
    const complaint = complaints?.get(complaintIn(notification) ?? "");
    if (complaint !== undefined) return { ...entry, complaint };
    const account = followerIn(notification);
    if (account === null) return entry;
    const byline = bylines.get(account) ?? { kind: "unknown" };
    return { ...entry, follower: { account, byline } };
  });
  return { ok: true, value: { items, nextCursor } };
}

/** Whether this version has words for the notification. */
const known = (notification: Notification) => notificationSentence(notification, "") !== UNKNOWN;

/** The account that a notification this version can show says follows now. */
function followerIn(notification: Notification): string | null {
  const { about } = notification;
  return known(notification) && about.kind === "followed" ? about.account : null;
}

/** The own post that a notification this version can show says others commented on. */
function commentedIn(notification: Notification): string | null {
  const { about } = notification;
  return known(notification) && about.kind === "post_commented" ? about.post_id : null;
}

/** The own complaint that a notification this version can show says was decided. */
function complaintIn(notification: Notification): string | null {
  const { about } = notification;
  return known(notification) && about.kind === "complaint_decided" ? about.complaint_id : null;
}

/**
 * What was decided on each complaint, by its id, from the newest page of the
 * statements and of the reports, which own it. Leaves out a decision that
 * stood after this complaint and fell later, after somebody else's. An editor
 * of `organisation` reads no reports of it, and so not the outcome of one.
 */
async function readComplaints(
  api: AccountApi,
  organisation: string | undefined,
): Promise<ReadonlyMap<string, MessageId>> {
  const voice = organisation !== undefined;
  const said = new Map<string, MessageId>();
  const add = (complaint: ComplaintState | undefined, reversedAt?: number | null) => {
    if (complaint?.state !== "decided") return;
    if (complaint.outcome === "reversed") {
      said.set(
        complaint.complaint_id,
        voice ? "notifications.voice.complaintReversed" : "notifications.complaintReversed",
      );
    } else if (complaint.outcome === "upheld" && reversedAt == null) {
      said.set(
        complaint.complaint_id,
        voice ? "notifications.voice.complaintUpheld" : "notifications.complaintUpheld",
      );
    }
  };
  const [statements, reports] = await Promise.all([
    api.readStatements(null, organisation),
    api.readReports(null, organisation),
  ]);
  if (statements.ok) {
    // Asking a person to look at a comment has a notification of its own.
    const { nextCursor: _, reviewStatements: _reviews, ...lists } = statements.value;
    for (const { complaint, reversed_at } of Object.values(lists).flat()) {
      add(complaint, reversed_at);
    }
  }
  if (reports.ok) {
    const { nextCursor: _, ...lists } = reports.value;
    for (const { decision } of Object.values(lists).flat()) {
      add(decision?.complaint, decision?.reversed_at);
    }
  }
  return said;
}

type SaidRole = (intl: IntlShape) => { readonly name: string; readonly means: string };

/** Reads a role by the words of its module, or `null` for one this version does not know. */
const roleOf =
  <R extends string>(roles: readonly R[], words: RoleWords<R>) =>
  (value: unknown): SaidRole | null => {
    const role = roles.find((known) => known === value);
    if (role === undefined) return null;
    return (intl) => ({ name: words.name(role, intl), means: words.means(role, intl) });
  };

/** What an entry says, by message id, and where its links lead. */
type EntryWords = {
  readonly sentence: MessageId;
  /** The day the sentence names, in seconds since the Unix epoch. */
  readonly since?: number;
  /** The role the sentence names, and what it allows. */
  readonly role?: SaidRole;
  readonly links: ReadonlyArray<{ readonly label: MessageId; readonly href: Href }>;
};

/**
 * The words of one kind, with the members of it this version knows: `kind`
 * alone, or with one id, or those of which `id` names the one for the links.
 * A link that needs the id gets it, with the reader's account, or for a person with the member that
 * `organisation` names in its place.
 * `since` names the member that holds the day of the sentence, and `role` reads
 * the member of that name.
 */
type KindWords = {
  readonly members: ReadonlySet<string>;
  readonly id?: string;
  readonly organisation?: string;
  readonly since?: string;
  readonly role?: (value: unknown) => SaidRole | null;
  readonly sentence: MessageId;
  readonly links: KindLinks;
  /** What it says of an organisation, whose id its links get for the reader's. Without it, no organisation gets the kind. */
  readonly voice?: { readonly sentence: MessageId; readonly links: KindLinks };
};

type KindLinks = ReadonlyArray<{
  readonly label: MessageId;
  readonly href: Href | ((id: string, account: string) => Href);
}>;

const VOICE_DECISIONS: KindLinks = [
  {
    label: "statements.voice.title",
    href: (_, organisation) => organisationDecisionsHref(organisation),
  },
];

const VOICE_REPORTS: KindLinks = [
  {
    label: "reports.voice.title",
    href: (_, organisation) => organisationReportsHref(organisation),
  },
];

/** The hub tells them to owners and admins alone, who act there. */
const VOICE_PROJECTS: KindLinks = [
  {
    label: "projects.voice.title",
    href: (_, organisation) => organisationProjectsHref(organisation),
  },
];

/** The hub tells the editors too, but shows the list to its owners alone, as the sentences say. */
const VOICE_SUPPORT: KindLinks = [
  {
    label: "money.organisation.received",
    href: (_, organisation) => organisationSupportHref(organisation),
  },
];

/** The words of a kind that leads to the terms of a request to work together. */
const ofTerms = (sentence: MessageId, voice: MessageId): KindWords => ({
  members: new Set(["kind", "request"]),
  sentence,
  links: [{ label: "collaborations.terms.open", href: (request) => termsHref(request) }],
  voice: { sentence: voice, links: [{ label: "collaborations.terms.open", href: termsHref }] },
});

/** The words of a kind that leads to the page of the parts of the terms, which is also the one of a partnership. */
const ofParts = (
  sentence: MessageId,
  voice: MessageId,
  label: MessageId = "collaborations.parts.open",
): KindWords => ({
  members: new Set(["kind", "request"]),
  sentence,
  links: [{ label, href: (request) => partsPath(request) }],
  voice: { sentence: voice, links: [{ label, href: partsPath }] },
});

/** Leads to the page where the person says that they take part, for the organisation that added them. */
const OFFERED_THREAD: [string, KindWords] = [
  "thread_offered",
  {
    members: new Set(["kind", "request", "organisation"]),
    id: "request",
    organisation: "organisation",
    sentence: "notifications.threadOffered",
    links: [{ label: "collaborations.thread.title", href: threadHref }],
  },
];

/** The kinds of requests to work together, whose pages a build may leave out. */
const COLLABORATION_KINDS: ReadonlyArray<[string, KindWords]> = [
  [
    "collaboration_requested",
    {
      members: new Set(["kind", "request"]),
      sentence: "notifications.collaborationRequested",
      links: [{ label: "collaborations.link", href: REQUESTS_PATH }],
      voice: {
        sentence: "notifications.voice.collaborationRequested",
        links: [
          {
            label: "collaborations.linkFor",
            href: (_, organisation) => requestsPath(organisation),
          },
        ],
      },
    },
  ],
  [
    "collaboration_accepted",
    ofTerms("notifications.collaborationAccepted", "notifications.voice.collaborationAccepted"),
  ],
  ["terms_written", ofTerms("notifications.termsWritten", "notifications.voice.termsWritten")],
  ["terms_signed", ofTerms("notifications.termsSigned", "notifications.voice.termsSigned")],
  [
    "draft_submitted",
    ofParts("notifications.draftSubmitted", "notifications.voice.draftSubmitted"),
  ],
  ["draft_approved", ofParts("notifications.draftApproved", "notifications.voice.draftApproved")],
  [
    "draft_changes_asked",
    ofParts("notifications.draftChangesAsked", "notifications.voice.draftChangesAsked"),
  ],
  [
    "draft_answer_due",
    ofParts("notifications.draftAnswerDue", "notifications.voice.draftAnswerDue"),
  ],
  [
    "part_paid",
    ofParts(
      "notifications.partPaid",
      "notifications.voice.partPaid",
      "notifications.openPartsOrPartnership",
    ),
  ],
  [
    "part_returned",
    ofParts(
      "notifications.partReturned",
      "notifications.voice.partReturned",
      "notifications.openPartsOrPartnership",
    ),
  ],
  [
    "part_objected",
    ofParts(
      "notifications.partObjected",
      "notifications.voice.partObjected",
      "notifications.openPartsOrPartnership",
    ),
  ],
  [
    "objection_decided",
    ofParts(
      "notifications.objectionDecided",
      "notifications.voice.objectionDecided",
      "notifications.openPartsOrPartnership",
    ),
  ],
  [
    "month_over",
    ofParts(
      "notifications.monthOver",
      "notifications.voice.monthOver",
      "collaborations.partnership.open",
    ),
  ],
  [
    "month_not_charged",
    ofParts(
      "notifications.monthNotCharged",
      "notifications.voice.monthNotCharged",
      "collaborations.partnership.open",
    ),
  ],
  [
    "partnership_ended",
    ofParts(
      "notifications.partnershipEnded",
      "notifications.voice.partnershipEnded",
      "collaborations.partnership.open",
    ),
  ],
  ["part_gone", ofParts("notifications.partGone", "notifications.voice.partGone")],
  [
    "part_live",
    {
      ...ofParts("notifications.partLive", "notifications.voice.partLive"),
      members: new Set(["kind", "request", "object_until"]),
      since: "object_until",
    },
  ],
  ...(MESSAGES_OFFERED ? [OFFERED_THREAD] : []),
];

/**
 * The kinds this version has words for. The link of a decision leads to a
 * page, not to the one statement or report: neither page has an address for
 * one, and an id in the address would stay in the browser's history.
 */
const KINDS: ReadonlyMap<string, KindWords> = new Map<string, KindWords>([
  ...(COLLABORATIONS_OFFERED ? COLLABORATION_KINDS : []),
  [
    "post_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.postRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.postRemoved", links: VOICE_DECISIONS },
    },
  ],
  [
    "topic_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.topicRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.topicRemoved", links: VOICE_DECISIONS },
    },
  ],
  [
    "area_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.areaRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.areaRemoved", links: VOICE_DECISIONS },
    },
  ],
  [
    "marked_as_ad",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.markedAsAd",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.markedAsAd", links: VOICE_DECISIONS },
    },
  ],
  [
    "comment_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.commentRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "story_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.storyRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.storyRemoved", links: VOICE_DECISIONS },
    },
  ],
  [
    "profile_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.profileRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "organisation_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.organisationRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.organisationRemoved", links: VOICE_DECISIONS },
    },
  ],
  [
    "project_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.projectRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.projectRemoved", links: VOICE_DECISIONS },
    },
  ],
  [
    "picture_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.pictureRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.pictureRemoved", links: VOICE_DECISIONS },
    },
  ],
  // Also in a build without the requests: a decision reaches the person it is about.
  [
    "request_removed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.requestRemoved",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.requestRemoved", links: VOICE_DECISIONS },
    },
  ],
  [
    "messages_warned",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.messagesWarned",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "account_suspended",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.accountSuspended",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "suspension_ended",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.suspensionEnded",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "removal_fell",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.removalFell",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.removalFell", links: VOICE_DECISIONS },
    },
  ],
  [
    "decision_taken_back",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.decisionTakenBack",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.decisionTakenBack", links: VOICE_DECISIONS },
    },
  ],
  [
    "data_given",
    {
      members: new Set(["kind", "order_id"]),
      sentence: "notifications.dataGiven",
      links: [{ label: "statements.link", href: "/decisions" }],
      voice: { sentence: "notifications.voice.dataGiven", links: VOICE_DECISIONS },
    },
  ],
  [
    "account_closed",
    {
      members: new Set(["kind", "case_id"]),
      sentence: "notifications.accountClosed",
      links: [{ label: "statements.link", href: "/decisions" }],
    },
  ],
  [
    "report_decided",
    {
      members: new Set(["kind", "report_id"]),
      sentence: "notifications.reportDecided",
      links: [{ label: "reports.link", href: "/reports" }],
      voice: { sentence: "notifications.voice.reportDecided", links: VOICE_REPORTS },
    },
  ],
  [
    "complaint_decided",
    {
      members: new Set(["kind", "complaint_id"]),
      sentence: "notifications.complaintDecided",
      links: [
        { label: "statements.link", href: "/decisions" },
        { label: "reports.link", href: "/reports" },
      ],
      voice: {
        sentence: "notifications.voice.complaintDecided",
        links: [...VOICE_DECISIONS, ...VOICE_REPORTS],
      },
    },
  ],
  [
    "post_commented",
    {
      members: new Set(["kind", "post_id"]),
      sentence: "notifications.postCommented",
      links: [{ label: "comments.open", href: commentsHref }],
      voice: {
        sentence: "notifications.voice.postCommented",
        links: [
          {
            label: "comments.open",
            href: (post, organisation) => commentsHref(post, organisation, undefined, organisation),
          },
        ],
      },
    },
  ],
  // Leads to the page that says until when, and lets the author take the post out.
  [
    "post_collected",
    {
      members: new Set(["kind", "post_id"]),
      sentence: "notifications.postCollected",
      links: [{ label: "collections.mine.title", href: OWN_COLLECTIONS_PATH }],
      voice: {
        sentence: "notifications.voice.postCollected",
        links: [
          {
            label: "collections.voice.title",
            href: (_, organisation) => organisationCollectionsHref(organisation),
          },
        ],
      },
    },
  ],
  [
    "comment_not_published",
    {
      members: new Set(["kind", "post_id"]),
      sentence: "notifications.commentNotPublished",
      links: [{ label: "comments.open", href: (post) => commentsHref(post) }],
    },
  ],
  [
    "appeal_decided",
    {
      members: new Set(["kind", "post_id"]),
      sentence: "notifications.appealDecided",
      links: [
        { label: "comments.open", href: (post) => commentsHref(post) },
        { label: "statements.link", href: "/decisions" },
      ],
    },
  ],
  [
    "support_received",
    {
      members: new Set(["kind", "payment"]),
      sentence: "notifications.supportReceived",
      links: [{ label: "money.received.title", href: RECEIVED_PATH }],
      voice: { sentence: "notifications.voice.supportReceived", links: VOICE_SUPPORT },
    },
  ],
  [
    "support_given_back",
    {
      members: new Set(["kind", "payment"]),
      sentence: "notifications.supportGivenBack",
      links: [{ label: "money.given.title", href: GIVEN_PATH }],
    },
  ],
  [
    "support_taken_back",
    {
      members: new Set(["kind", "payment"]),
      sentence: "notifications.supportTakenBack",
      links: [{ label: "money.received.title", href: RECEIVED_PATH }],
      voice: { sentence: "notifications.voice.supportTakenBack", links: VOICE_SUPPORT },
    },
  ],
  [
    "monthly_charge_failed",
    {
      members: new Set(["kind", "support"]),
      sentence: "notifications.monthlyChargeFailed",
      links: [{ label: "money.monthly.title", href: MONTHLY_PATH }],
    },
  ],
  [
    "monthly_ended",
    {
      members: new Set(["kind", "support"]),
      sentence: "notifications.monthlyEnded",
      links: [{ label: "money.monthly.title", href: MONTHLY_PATH }],
    },
  ],
  [
    "monthly_terms_changed",
    {
      members: new Set(["kind", "support"]),
      sentence: "notifications.monthlyTermsChanged",
      links: [{ label: "money.monthly.title", href: MONTHLY_PATH }],
    },
  ],
  [
    "monthly_commission_changed",
    {
      members: new Set(["kind", "support"]),
      sentence: "notifications.monthlyCommissionChanged",
      links: [{ label: "money.monthly.title", href: MONTHLY_PATH }],
    },
  ],
  [
    "payout_failed",
    {
      members: new Set(["kind", "payout"]),
      sentence: "notifications.payoutFailed",
      links: [{ label: "money.receive.title", href: RECEIVE_PATH }],
    },
  ],
  [
    "organisation_payout_failed",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.organisationPayoutFailed",
      links: [{ label: "money.receive.title", href: (id) => organisationMoneyHref(id) }],
    },
  ],
  [
    "payout_bank_changed",
    {
      members: new Set(["kind"]),
      sentence: "notifications.payoutBankChanged",
      links: [{ label: "money.receive.title", href: RECEIVE_PATH }],
    },
  ],
  [
    "organisation_payout_bank_changed",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.organisationPayoutBankChanged",
      links: [{ label: "money.receive.title", href: (id) => organisationMoneyHref(id) }],
    },
  ],
  [
    "organisation_login_open",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.organisationLoginOpen",
      links: [{ label: "money.receive.title", href: (id) => organisationMoneyHref(id) }],
    },
  ],
  // The app shows no stories of a project yet, so it does not know one that
  // names its project.
  [
    "story_mentioned",
    {
      members: new Set(["kind", "story_id", "account"]),
      id: "account",
      sentence: "notifications.storyMentioned",
      links: [{ label: "stories.open", href: (account) => storiesHref(account) }],
    },
  ],
  // The follower's name is the link: see `NotificationsScreen`.
  [
    "followed",
    { members: new Set(["kind", "account"]), sentence: "notifications.followed", links: [] },
  ],
  [
    "organisation_invited",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.organisationInvited",
      links: [{ label: "organisations.link", href: ORGANISATIONS_PATH }],
    },
  ],
  [
    "organisation_role_changed",
    {
      members: new Set(["kind", "organisation", "role"]),
      id: "organisation",
      role: roleOf(ORGANISATION_ROLES, ORGANISATION_ROLE_WORDS),
      sentence: "notifications.organisationRoleChanged",
      links: [{ label: "notifications.openOrganisation", href: (id) => organisationHref(id) }],
    },
  ],
  [
    "key_shared",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.keyShared",
      links: [{ label: "voice.seeDevices", href: (id) => organisationDevicesHref(id) }],
    },
  ],
  [
    "organisation_key_changed",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.organisationKeyChanged",
      links: [{ label: "mainKey.title", href: (id) => organisationKeyHref(id) }],
    },
  ],
  [
    "organisation_key_replaced",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.organisationKeyReplaced",
      links: [{ label: "mainKey.title", href: (id) => organisationKeyHref(id) }],
    },
  ],
  [
    "website_unproven",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.websiteUnproven",
      links: [{ label: "notifications.openOrganisation", href: (id) => organisationHref(id) }],
    },
  ],
  [
    "verification_ended",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.verificationEnded",
      links: [{ label: "notifications.openOrganisation", href: (id) => organisationHref(id) }],
    },
  ],
  [
    "website_taken",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.websiteTaken",
      links: [{ label: "notifications.openOrganisation", href: (id) => organisationHref(id) }],
    },
  ],
  // The hub kept no name, so the list shows what is left.
  [
    "organisation_deleted",
    {
      members: new Set(["kind", "organisation"]),
      sentence: "notifications.organisationDeleted",
      links: [{ label: "organisations.link", href: ORGANISATIONS_PATH }],
    },
  ],
  // The page is its link, as for every other page: its name would be one more
  // read for each, and the hub gives none of a private project the author left.
  [
    "post_off_organisation",
    {
      members: new Set(["kind", "post_id", "organisation"]),
      id: "post_id",
      organisation: "organisation",
      sentence: "notifications.postOffOrganisation",
      links: [
        { label: "places.title", href: (post) => postPagesHref(post) },
        {
          label: "notifications.openOrganisation",
          href: (_, organisation) => organisationPageHref(organisation),
        },
      ],
    },
  ],
  [
    "post_off_project",
    {
      members: new Set(["kind", "post_id", "project"]),
      id: "post_id",
      organisation: "project",
      sentence: "notifications.postOffProject",
      links: [
        { label: "places.title", href: (post) => postPagesHref(post) },
        { label: "notifications.openProject", href: (_, project) => projectHref(project) },
      ],
      voice: { sentence: "notifications.voice.postOffProject", links: VOICE_PROJECTS },
    },
  ],
  [
    "story_off_project",
    {
      members: new Set(["kind", "story_id", "project"]),
      id: "project",
      sentence: "notifications.storyOffProject",
      links: [{ label: "notifications.openProject", href: (project) => projectHref(project) }],
      voice: { sentence: "notifications.voice.storyOffProject", links: VOICE_PROJECTS },
    },
  ],
  [
    "project_invited",
    {
      members: new Set(["kind", "project"]),
      sentence: "notifications.projectInvited",
      links: [{ label: "projects.link", href: PROJECTS_PATH }],
      voice: { sentence: "notifications.voice.projectInvited", links: VOICE_PROJECTS },
    },
  ],
  [
    "project_owned",
    {
      members: new Set(["kind", "project"]),
      sentence: "notifications.projectOwned",
      links: [{ label: "notifications.openProject", href: (project) => projectHref(project) }],
      voice: { sentence: "notifications.voice.projectOwned", links: VOICE_PROJECTS },
    },
  ],
  [
    "project_role_changed",
    {
      members: new Set(["kind", "project", "role"]),
      id: "project",
      role: roleOf(PROJECT_ROLES, PROJECT_ROLE_WORDS),
      sentence: "notifications.projectRoleChanged",
      links: [{ label: "notifications.openProject", href: (project) => projectHref(project) }],
      voice: { sentence: "notifications.voice.projectRoleChanged", links: VOICE_PROJECTS },
    },
  ],
  [
    "project_passed_on",
    {
      members: new Set(["kind", "project"]),
      sentence: "notifications.projectPassedOn",
      links: [{ label: "notifications.openProject", href: (project) => projectHref(project) }],
      voice: { sentence: "notifications.voice.projectPassedOn", links: VOICE_PROJECTS },
    },
  ],
  [
    "project_archived",
    {
      members: new Set(["kind", "project"]),
      sentence: "notifications.projectArchived",
      links: [{ label: "notifications.openProject", href: (project) => projectHref(project) }],
      voice: { sentence: "notifications.voice.projectArchived", links: VOICE_PROJECTS },
    },
  ],
  [
    "project_named",
    {
      members: new Set(["kind", "project"]),
      sentence: "notifications.projectNamed",
      links: [{ label: "projects.link", href: PROJECTS_PATH }],
    },
  ],
  [
    "share_offered",
    {
      members: new Set(["kind", "project"]),
      sentence: "notifications.shareOffered",
      links: [{ label: "money.shares.title", href: (project) => projectSharesHref(project) }],
      voice: {
        sentence: "notifications.voice.shareOffered",
        links: [{ label: "money.shares.title", href: projectSharesHref }],
      },
    },
  ],
  [
    "project_announced",
    {
      members: new Set(["kind", "project", "public_at"]),
      since: "public_at",
      sentence: "notifications.projectAnnounced",
      links: [{ label: "notifications.openProject", href: (project) => projectHref(project) }],
      voice: { sentence: "notifications.voice.projectAnnounced", links: VOICE_PROJECTS },
    },
  ],
  [
    "project_part_expected",
    {
      members: new Set(["kind", "project", "part_from"]),
      since: "part_from",
      sentence: "notifications.projectPartExpected",
      links: [{ label: "notifications.openProject", href: (project) => projectHref(project) }],
      voice: { sentence: "notifications.voice.projectPartExpected", links: VOICE_PROJECTS },
    },
  ],
]);

const UNKNOWN: EntryWords = { sentence: "notifications.unknown", links: [] };

/**
 * What an entry of `account` says, or with `voice` one of the organisation
 * whose id `account` is. A kind this version has no words for, a member of a
 * known kind it does not know, or a known kind without the id its members
 * name says that the app cannot show it, with no link: never another
 * kind's sentence.
 */
export function notificationSentence(
  notification: Notification,
  account: string,
  voice = false,
): EntryWords {
  // Read as unknown: a newer hub may send what the generated types do not name.
  const about: unknown = notification.about;
  if (
    typeof about !== "object" ||
    about === null ||
    !("kind" in about) ||
    typeof about.kind !== "string"
  ) {
    return UNKNOWN;
  }
  const words = KINDS.get(about.kind);
  if (words === undefined || !onlyKnownMembers(about, words.members)) return UNKNOWN;
  const values = new Map<string, unknown>(Object.entries(about));
  values.delete("kind");
  const since = words.since === undefined ? undefined : values.get(words.since);
  if (words.since !== undefined && typeof since !== "number") return UNKNOWN;
  const role = words.role?.(values.get("role"));
  if (role === null) return UNKNOWN;
  const id = [...values].find(([member]) =>
    words.id === undefined
      ? words.members.has(member) && member !== words.since
      : member === words.id,
  )?.[1];
  // A kind that names nothing is about the reader.
  const named = words.members.size === 1 ? account : id;
  const by = voice || words.organisation === undefined ? account : values.get(words.organisation);
  if (typeof named !== "string" || named === "" || typeof by !== "string") return UNKNOWN;
  const said = voice ? words.voice : words;
  if (said === undefined) return UNKNOWN;
  const links = said.links.map(({ label, href }) => ({
    label,
    href: typeof href === "function" ? href(named, by) : href,
  }));
  return {
    sentence: said.sentence,
    ...(typeof since === "number" && { since }),
    ...(role && { role }),
    links,
  };
}
