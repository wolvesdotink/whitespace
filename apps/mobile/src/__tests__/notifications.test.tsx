// The account's notifications: what an entry says for each kind and where
// it links, the page with its link to the statements and the names of
// followers, and the mark for something new: when it asks, where it shows,
// and that the remembered id takes it away.

import { MESSAGES, type MessageId } from "@whitespace/i18n";
import { Link, router } from "expo-router";
import { act, fireEvent, screen, within } from "expo-router/testing-library";
import { AppState, Platform } from "react-native";
import TabsLayout from "../app/(tabs)/_layout";
import { isolate } from "../i18n/isolate";
import { NotificationsScreen } from "../notifications/NotificationsScreen";
import { notificationSentence } from "../notifications/notifications";
import { OwnProfileScreen } from "../profile/OwnProfileScreen";
import type { AccountApi, Notification } from "../session/controller";
import { storesFor } from "../state/accountStores";
import {
  deferred,
  imagePost,
  memoryApi,
  OWN,
  photo,
  profileOf,
  textPost,
} from "../testing/memoryApi";
import { memoryStorage } from "../testing/memoryStorage";
import { renderScreens } from "../testing/screens";

jest.mock("../collaborations/offered", () => ({ COLLABORATIONS_OFFERED: true }));
jest.mock("../messages/offered", () => ({ MESSAGES_OFFERED: true }));

const en = MESSAGES.en;
const CASE = "9".repeat(32);
const REPORT = "7".repeat(32);
const COMPLAINT = "5".repeat(32);
const POST = "01".repeat(33);
const ADA = "b".repeat(32);
const NORTH = "c".repeat(32);
const DECISIONS = `/organisation-decisions/${NORTH}`;
const REPORTS = `/organisation-reports/${NORTH}`;
const PROJECTS = `/organisation-projects/${NORTH}`;
const TERMS = `/request-terms/${CASE}?organisation=${NORTH}`;
const SUPPORT = `/organisation-support/${NORTH}`;
const PARTS = `/request-parts/${CASE}?organisation=${NORTH}`;
const HIDDEN = { includeHiddenElements: true };

let mockApi: AccountApi | null = null;
jest.mock("../session/SessionProvider", () => ({ useAccountApi: () => mockApi }));

function notification(id: number, about: Record<string, unknown> | null): Notification {
  const base: Notification = {
    id,
    made_at: 1_800_000_000,
    about: { kind: "post_removed", case_id: CASE },
  };
  // A newer hub's kinds and members, which the generated types do not name.
  return Object.assign(base, { about });
}

const removal = (id: number) => notification(id, { kind: "post_removed", case_id: CASE });

it.each<[string, Record<string, unknown> | null, MessageId, string[]]>([
  [
    "a decided report",
    { kind: "report_decided", report_id: REPORT },
    "notifications.reportDecided",
    ["/reports"],
  ],
  [
    "a decided report with a member it does not know",
    { kind: "report_decided", report_id: REPORT, outcome: "removed" },
    "notifications.unknown",
    [],
  ],
  [
    "a topic taken off a post",
    { kind: "topic_removed", case_id: CASE },
    "notifications.topicRemoved",
    ["/decisions"],
  ],
  [
    "a place taken off a post",
    { kind: "area_removed", case_id: CASE },
    "notifications.areaRemoved",
    ["/decisions"],
  ],
  [
    "the mark of an advertisement",
    { kind: "marked_as_ad", case_id: CASE },
    "notifications.markedAsAd",
    ["/decisions"],
  ],
  [
    "a removal with a member it does not know",
    { kind: "post_removed", case_id: CASE, post_id: "p" },
    "notifications.unknown",
    [],
  ],
  [
    "a removed comment",
    { kind: "comment_removed", case_id: CASE },
    "notifications.commentRemoved",
    ["/decisions"],
  ],
  [
    "a removed comment with a member it does not know",
    { kind: "comment_removed", case_id: CASE, comment_id: "c" },
    "notifications.unknown",
    [],
  ],
  [
    "a suspension",
    { kind: "account_suspended", case_id: CASE },
    "notifications.accountSuspended",
    ["/decisions"],
  ],
  [
    "a suspension that a moderator ended",
    { kind: "suspension_ended", case_id: CASE },
    "notifications.suspensionEnded",
    ["/decisions"],
  ],
  [
    "a removal that an order carried no longer",
    { kind: "removal_fell", case_id: CASE },
    "notifications.removalFell",
    ["/decisions"],
  ],
  [
    "a decision that staff took back",
    { kind: "decision_taken_back", case_id: CASE },
    "notifications.decisionTakenBack",
    ["/decisions"],
  ],
  [
    "data that an authority got",
    { kind: "data_given", order_id: CASE },
    "notifications.dataGiven",
    ["/decisions"],
  ],
  [
    "a closed account",
    { kind: "account_closed", case_id: CASE },
    "notifications.accountClosed",
    ["/decisions"],
  ],
  [
    "a warning for messages",
    { kind: "messages_warned", case_id: CASE },
    "notifications.messagesWarned",
    ["/decisions"],
  ],
  [
    "a removed story",
    { kind: "story_removed", case_id: CASE },
    "notifications.storyRemoved",
    ["/decisions"],
  ],
  [
    "a removed profile",
    { kind: "profile_removed", case_id: CASE },
    "notifications.profileRemoved",
    ["/decisions"],
  ],
  [
    "a removed page of an organisation",
    { kind: "organisation_removed", case_id: CASE },
    "notifications.organisationRemoved",
    ["/decisions"],
  ],
  [
    "a removed page of a project",
    { kind: "project_removed", case_id: CASE },
    "notifications.projectRemoved",
    ["/decisions"],
  ],
  [
    "a removed picture of a page",
    { kind: "picture_removed", case_id: CASE },
    "notifications.pictureRemoved",
    ["/decisions"],
  ],
  [
    "removed words in a request to work together",
    { kind: "request_removed", case_id: CASE },
    "notifications.requestRemoved",
    ["/decisions"],
  ],
  [
    "a decided complaint",
    { kind: "complaint_decided", complaint_id: COMPLAINT },
    "notifications.complaintDecided",
    ["/decisions", "/reports"],
  ],
  [
    "a decided complaint with a member it does not know",
    { kind: "complaint_decided", complaint_id: COMPLAINT, outcome: "upheld" },
    "notifications.unknown",
    [],
  ],
  [
    "a decided complaint without its id",
    { kind: "complaint_decided", complaint_id: "" },
    "notifications.unknown",
    [],
  ],
  [
    "comments on a post",
    { kind: "post_commented", post_id: POST },
    "notifications.postCommented",
    [`/post-comments/${POST}?author=${OWN}`],
  ],
  [
    "a post in a collection",
    { kind: "post_collected", post_id: POST },
    "notifications.postCollected",
    ["/in-collections"],
  ],
  [
    "a comment that was not published",
    { kind: "comment_not_published", post_id: POST },
    "notifications.commentNotPublished",
    [`/post-comments/${POST}`],
  ],
  [
    "a decided appeal",
    { kind: "appeal_decided", post_id: POST },
    "notifications.appealDecided",
    [`/post-comments/${POST}`, "/decisions"],
  ],
  [
    "a mention in a story",
    { kind: "story_mentioned", story_id: POST, account: ADA },
    "notifications.storyMentioned",
    [`/account-stories/${ADA}`],
  ],
  [
    "a mention in a story of a project",
    { kind: "story_mentioned", story_id: POST, account: ADA, project: CASE },
    "notifications.unknown",
    [],
  ],
  ["a follower", { kind: "followed", account: ADA }, "notifications.followed", []],
  [
    "an invitation",
    { kind: "organisation_invited", organisation: CASE },
    "notifications.organisationInvited",
    ["/your-organisations"],
  ],
  [
    "a key that a new device got",
    { kind: "key_shared", organisation: CASE },
    "notifications.keyShared",
    [`/organisation-devices/${CASE}`],
  ],
  [
    "a main key that the old one confirmed",
    { kind: "organisation_key_changed", organisation: CASE },
    "notifications.organisationKeyChanged",
    [`/organisation-key/${CASE}`],
  ],
  [
    "a main key that the website confirmed",
    { kind: "organisation_key_replaced", organisation: CASE },
    "notifications.organisationKeyReplaced",
    [`/organisation-key/${CASE}`],
  ],
  [
    "a request to work together",
    { kind: "collaboration_requested", request: CASE },
    "notifications.collaborationRequested",
    ["/working-together"],
  ],
  [
    "a request of the account that somebody accepted",
    { kind: "collaboration_accepted", request: CASE },
    "notifications.collaborationAccepted",
    [`/request-terms/${CASE}`],
  ],
  [
    "terms that the other side wrote",
    { kind: "terms_written", request: CASE },
    "notifications.termsWritten",
    [`/request-terms/${CASE}`],
  ],
  [
    "terms that the other side signed",
    { kind: "terms_signed", request: CASE },
    "notifications.termsSigned",
    [`/request-terms/${CASE}`],
  ],
  [
    "messages that an organisation added the account to",
    { kind: "thread_offered", request: CASE, organisation: NORTH },
    "notifications.threadOffered",
    [`/request-messages/${CASE}?organisation=${NORTH}`],
  ],
  [
    "such messages without the organisation",
    { kind: "thread_offered", request: CASE },
    "notifications.unknown",
    [],
  ],
  [
    "a website without its code",
    { kind: "website_unproven", organisation: CASE },
    "notifications.websiteUnproven",
    [`/organisation/${CASE}`],
  ],
  [
    "a verification that ended",
    { kind: "verification_ended", organisation: CASE },
    "notifications.verificationEnded",
    [`/organisation/${CASE}`],
  ],
  [
    "a website that another organisation has now",
    { kind: "website_taken", organisation: CASE },
    "notifications.websiteTaken",
    [`/organisation/${CASE}`],
  ],
  [
    "an organisation that was deleted",
    { kind: "organisation_deleted", organisation: CASE },
    "notifications.organisationDeleted",
    ["/your-organisations"],
  ],
  [
    "a post taken off an organisation's page",
    { kind: "post_off_organisation", post_id: POST, organisation: CASE },
    "notifications.postOffOrganisation",
    [`/post-pages/${POST}`, `/organisation-page/${CASE}`],
  ],
  [
    "a post taken off a project",
    { kind: "post_off_project", post_id: POST, project: CASE },
    "notifications.postOffProject",
    [`/post-pages/${POST}`, `/project/${CASE}`],
  ],
  [
    "a story taken off a project",
    { kind: "story_off_project", story_id: POST, project: CASE },
    "notifications.storyOffProject",
    [`/project/${CASE}`],
  ],
  [
    "an invitation to a project",
    { kind: "project_invited", project: CASE },
    "notifications.projectInvited",
    ["/your-projects"],
  ],
  [
    "a project that the account owns now",
    { kind: "project_owned", project: CASE },
    "notifications.projectOwned",
    [`/project/${CASE}`],
  ],
  [
    "another role in a project",
    { kind: "project_role_changed", project: CASE, role: "admin" },
    "notifications.projectRoleChanged",
    [`/project/${CASE}`],
  ],
  [
    "another role in an organisation",
    { kind: "organisation_role_changed", role: "editor", organisation: CASE },
    "notifications.organisationRoleChanged",
    [`/organisation/${CASE}`],
  ],
  [
    "a role that this version does not know",
    { kind: "organisation_role_changed", organisation: CASE, role: "treasurer" },
    "notifications.unknown",
    [],
  ],
  [
    "a project that has another owner",
    { kind: "project_passed_on", project: CASE },
    "notifications.projectPassedOn",
    [`/project/${CASE}`],
  ],
  [
    "a project that is archived",
    { kind: "project_archived", project: CASE },
    "notifications.projectArchived",
    [`/project/${CASE}`],
  ],
  [
    "a project in which the account acts for an organisation",
    { kind: "project_named", project: CASE },
    "notifications.projectNamed",
    ["/your-projects"],
  ],
  [
    "a share that waits for a yes",
    { kind: "share_offered", project: CASE },
    "notifications.shareOffered",
    [`/project-shares/${CASE}`],
  ],
  [
    "a project of the account that goes public",
    { kind: "project_announced", project: CASE, public_at: 1_800_000_000 },
    "notifications.projectAnnounced",
    [`/project/${CASE}`],
  ],
  [
    "a part that went live",
    { kind: "part_live", request: CASE, object_until: 1_800_000_000 },
    "notifications.partLive",
    [`/request-parts/${CASE}`],
  ],
  [
    "a project that goes public with its first paid part",
    { kind: "project_part_expected", project: CASE, part_from: 1_800_000_000 },
    "notifications.projectPartExpected",
    [`/project/${CASE}`],
  ],
  [
    "a project that goes public without the day",
    { kind: "project_announced", project: CASE },
    "notifications.unknown",
    [],
  ],
  [
    "a project that goes public with a paid part, without the day",
    { kind: "project_part_expected", project: CASE },
    "notifications.unknown",
    [],
  ],
  [
    "support with money",
    { kind: "support_received", payment: CASE },
    "notifications.supportReceived",
    ["/support-received"],
  ],
  [
    "money of the account that comes back",
    { kind: "support_given_back", payment: CASE },
    "notifications.supportGivenBack",
    ["/support-given"],
  ],
  [
    "money that went back to who gave it",
    { kind: "support_taken_back", payment: CASE },
    "notifications.supportTakenBack",
    ["/support-received"],
  ],
  [
    "a month that could not be charged",
    { kind: "monthly_charge_failed", support: CASE },
    "notifications.monthlyChargeFailed",
    ["/support-monthly"],
  ],
  [
    "a monthly support that ended",
    { kind: "monthly_ended", support: CASE },
    "notifications.monthlyEnded",
    ["/support-monthly"],
  ],
  [
    "new terms for a monthly support",
    { kind: "monthly_terms_changed", support: CASE },
    "notifications.monthlyTermsChanged",
    ["/support-monthly"],
  ],
  [
    "another commission on a monthly support",
    { kind: "monthly_commission_changed", support: CASE },
    "notifications.monthlyCommissionChanged",
    ["/support-monthly"],
  ],
  [
    "a returned payout",
    { kind: "payout_failed", payout: CASE },
    "notifications.payoutFailed",
    ["/receive-money"],
  ],
  [
    "a returned payout of an organisation",
    { kind: "organisation_payout_failed", organisation: CASE },
    "notifications.organisationPayoutFailed",
    [`/organisation-money/${CASE}`],
  ],
  [
    "another bank account for payouts",
    { kind: "payout_bank_changed" },
    "notifications.payoutBankChanged",
    ["/receive-money"],
  ],
  [
    "another one of an organisation",
    { kind: "organisation_payout_bank_changed", organisation: CASE },
    "notifications.organisationPayoutBankChanged",
    [`/organisation-money/${CASE}`],
  ],
  [
    "a former owner who may still have the login",
    { kind: "organisation_login_open", organisation: CASE },
    "notifications.organisationLoginOpen",
    [`/organisation-money/${CASE}`],
  ],
  ["a notification that says nothing of what it is about", null, "notifications.unknown", []],
])("an entry for %s says what its kind and members allow", (_, about, sentence, hrefs) => {
  const words = notificationSentence(notification(1, about), OWN);
  expect([words.sentence, words.links.map((l) => Link.resolveHref(l.href))]).toEqual([
    sentence,
    hrefs,
  ]);
});

it("says which role somebody has now, and what it may do", async () => {
  const memory = memoryApi({
    notifications: [
      notification(2, { kind: "organisation_role_changed", organisation: CASE, role: "editor" }),
      notification(1, { kind: "project_role_changed", project: CASE, role: "contributor" }),
    ],
  });
  await renderScreens(memory.api, { index: () => <NotificationsScreen api={memory.api} /> });
  const [organisation, project] = await screen.findAllByTestId("notification");
  expect(organisation).toHaveTextContent(
    `Your role in an organisation changed. It is Editor now.${en["organisations.roleMeans.editor"]}`,
    { exact: false },
  );
  expect(project).toHaveTextContent(
    `Your role in a project changed. It is Contributor now.${en["projects.roleMeans.contributor"]}`,
    { exact: false },
  );
});

it("shows each notification under its day, and links a removal to the statements", async () => {
  // A month later, so that the day reads as a date and not as "Today".
  const now = jest.spyOn(Date, "now").mockReturnValue(1_802_678_400_000);
  const memory = memoryApi({
    notifications: [
      notification(3, { kind: "project_announced", project: CASE, public_at: 1_800_000_000 }),
      notification(2, { kind: "comment_liked" }),
      removal(1),
    ],
  });
  await renderScreens(memory.api, {
    index: () => <NotificationsScreen api={memory.api} />,
    decisions: () => null,
  });
  const [announced, unknown, removed] = await screen.findAllByTestId("notification");
  if (!announced || !unknown || !removed) throw new Error("three notifications");
  expect(
    within(announced).getByText(/^From January 1[45], 2027 on, everyone sees/),
  ).toBeOnTheScreen();
  // All three came on one day, whose name stands once over them.
  expect(screen.getAllByRole("heading", { name: /^Jan 1[45]$/ })).toHaveLength(1);
  for (const row of [unknown, removed]) {
    expect(within(row).getByLabelText(/^January 1[45], 2027/)).toBeOnTheScreen();
  }
  expect(within(unknown).getByText(en["notifications.unknown"])).toBeOnTheScreen();
  expect(within(unknown).queryByRole("link")).toBeNull();
  expect(within(removed).getByText(en["notifications.postRemoved"])).toBeOnTheScreen();
  await fireEvent.press(within(removed).getByRole("link", { name: en["statements.link"] }));
  expect(screen).toHavePathname("/decisions");
  now.mockRestore();
});

it("names a follower and leads to their page, until the reader blocks them", async () => {
  const memory = memoryApi({
    notifications: [notification(2, { kind: "followed", account: ADA }), removal(1)],
    profiles: new Map([[ADA, profileOf(ADA, "ada", "Ada")]]),
  });
  await renderScreens(memory.api, { index: () => <NotificationsScreen api={memory.api} /> });
  const name = `${isolate("Ada")}, @${isolate("ada")}, open their page`;
  await fireEvent.press(await screen.findByRole("link", { name }));
  expect(screen).toHavePathname("/u/ada");
  await act(async () => router.back());
  await act(async () => void (await storesFor(memory.api).blockStore.change(ADA, true)));
  expect(screen.queryByText("Ada")).toBeNull();
  expect(screen.getByText(en["notifications.postRemoved"])).toBeOnTheScreen();
});

it("names the post that others commented on by its words, or by its day without any", async () => {
  const about = (id: number, post: string) =>
    notification(id, { kind: "post_commented", post_id: post });
  const photos = "02".repeat(33);
  const memory = memoryApi({
    notifications: [about(3, POST), about(2, photos), about(1, "03".repeat(33))],
    posts: new Map([
      [
        OWN,
        [
          textPost(POST, OWN, "Fog over\n the pier.", 1_800_000_000),
          imagePost(photos, OWN, [photo("1")], 1_800_000_000),
        ],
      ],
    ]),
  });
  await renderScreens(memory.api, { index: () => <NotificationsScreen api={memory.api} /> });
  const [words, day, gone] = await screen.findAllByTestId("notification");
  if (!words || !day || !gone) throw new Error("three notifications");
  expect(within(words).getByText(`Your post: ${isolate("Fog over the pier.")}`)).toBeOnTheScreen();
  expect(within(day).getByText("Your post of January 15, 2027")).toBeOnTheScreen();
  expect(within(gone).queryByText(/^Your post/)).toBeNull();
});

it("says what was decided on a complaint about a decision or a report, or only that it was", async () => {
  const about = (id: number, complaint: string) =>
    notification(id, { kind: "complaint_decided", complaint_id: complaint });
  const decided = (complaint_id: string, outcome: "upheld" | "reversed") => {
    const at = { lodged_at: 1_800_000_000, decided_at: 1_800_000_000 };
    return { state: "decided", complaint_id, ...at, outcome, reasons: "Read again." } as const;
  };
  const won = "6".repeat(32);
  const fellLater = "8".repeat(32);
  const memory = memoryApi({
    notifications: [
      ...[about(4, won), about(3, COMPLAINT)],
      ...[about(2, "4".repeat(32)), about(1, fellLater)],
    ],
    statements: [
      {
        ...{ case_id: CASE, content: { kind: "post", author: OWN, post_id: POST } },
        ...{ outcome: "removed", reach: "platform", started_by: "report", automated: false },
        ...{ decided_at: 1_800_000_000, explanation: "A threat.", media_delisted: false },
        complaint: decided(won, "reversed"),
      },
    ],
    reports: [
      {
        ...{ report_id: REPORT, received_at: 1_800_000_000, category: "hate", post_id: POST },
        decision: {
          ...{ decided_at: 1_800_000_000, outcome: "no_action", automated: false },
          complaint: decided(COMPLAINT, "upheld"),
        },
      },
      {
        ...{ report_id: CASE, received_at: 1_800_000_000, category: "hate", post_id: POST },
        decision: {
          ...{ decided_at: 1_800_000_000, outcome: "removed", automated: false },
          ...{ reversed_at: 1_800_000_100, complaint: decided(fellLater, "upheld") },
        },
      },
    ],
  });
  await renderScreens(memory.api, { index: () => <NotificationsScreen api={memory.api} /> });
  const [reversed, upheld, ...rest] = await screen.findAllByTestId("notification");
  if (!reversed || !upheld) throw new Error("four notifications");
  expect(within(reversed).getByText(en["notifications.complaintReversed"])).toBeOnTheScreen();
  expect(within(upheld).getByText(en["notifications.complaintUpheld"])).toBeOnTheScreen();
  expect(rest).toHaveLength(2);
  for (const entry of rest) {
    expect(within(entry).getByText(en["notifications.complaintDecided"])).toBeOnTheScreen();
  }
});

it.each<[string, string, Record<string, unknown>, RegExp, string[]]>([
  ["a removed post", "post_removed", { case_id: CASE }, /^Whitespace removed a post/, [DECISIONS]],
  ["a topic", "topic_removed", { case_id: CASE }, /took the topic off a post/, [DECISIONS]],
  ["a place", "area_removed", { case_id: CASE }, /took the place off a post/, [DECISIONS]],
  ["the mark", "marked_as_ad", { case_id: CASE }, /organisation published as adv/, [DECISIONS]],
  ["a removed story", "story_removed", { case_id: CASE }, /removed a story/, [DECISIONS]],
  ["its removed page", "organisation_removed", { case_id: CASE }, /page of the org/, [DECISIONS]],
  ["a removed project", "project_removed", { case_id: CASE }, /page of a project/, [DECISIONS]],
  ["a removed picture", "picture_removed", { case_id: CASE }, /picture of a page/, [DECISIONS]],
  [
    "a complaint",
    "complaint_decided",
    { complaint_id: COMPLAINT },
    /a complaint/,
    [DECISIONS, REPORTS],
  ],
  ["a report", "report_decided", { report_id: REPORT }, /decided on a report of/, [REPORTS]],
  [
    "a comment",
    "post_commented",
    { post_id: POST },
    /^Somebody commented on a post of the organisation/,
    [`/post-comments/${POST}?author=${NORTH}&organisation=${NORTH}`],
  ],
  [
    "a post in a collection",
    "post_collected",
    { post_id: POST },
    /chose a post of the organisation for a collection/,
    [`/organisation-collections/${NORTH}`],
  ],
  ["an invitation", "project_invited", { project: CASE }, /invited the organisation/, [PROJECTS]],
  [
    "a project it owns",
    "project_owned",
    { project: CASE },
    /is the owner of a project/,
    [PROJECTS],
  ],
  [
    "a project that goes public",
    "project_announced",
    { project: CASE, public_at: 1_800_000_000 },
    /a project the organisation is in/,
    [PROJECTS],
  ],
  [
    "a project with paid work",
    "project_part_expected",
    { project: CASE, part_from: 1_800_000_000 },
    /a project the organisation is in agreed on paid work/,
    [PROJECTS],
  ],
  [
    "another role",
    "project_role_changed",
    { project: CASE, role: "admin" },
    /The organisation's role in a project/,
    [PROJECTS],
  ],
  [
    "a project with another owner",
    "project_passed_on",
    { project: CASE },
    /project the organisation is in has another owner/,
    [PROJECTS],
  ],
  [
    "an archived project",
    "project_archived",
    { project: CASE },
    /project the organisation is in is archived/,
    [PROJECTS],
  ],
  [
    "words removed from a request",
    "request_removed",
    { case_id: CASE },
    /for the org/,
    [DECISIONS],
  ],
  [
    "a request",
    "collaboration_requested",
    { request: CASE },
    /asks the organisation/,
    [`/working-together?organisation=${NORTH}`],
  ],
  ["an accepted request", "collaboration_accepted", { request: CASE }, /accepted a/, [TERMS]],
  ["written terms", "terms_written", { request: CASE }, /wrote terms/, [TERMS]],
  ["signed terms", "terms_signed", { request: CASE }, /signed terms/, [TERMS]],
  ["a draft", "draft_submitted", { request: CASE }, /submitted a draft/, [PARTS]],
  ["a yes to its draft", "draft_approved", { request: CASE }, /is approved/, [PARTS]],
  ["a wish for changes", "draft_changes_asked", { request: CASE }, /asks for changes/, [PARTS]],
  ["a draft that still waits", "draft_answer_due", { request: CASE }, /still waits/, [PARTS]],
  ["a paid part", "part_paid", { request: CASE }, /is paid/, [PARTS]],
  ["the money for a part", "part_returned", { request: CASE }, /went back/, [PARTS]],
  ["an objection", "part_objected", { request: CASE }, /objected/, [PARTS]],
  ["what staff decided", "objection_decided", { request: CASE }, /decided/, [PARTS]],
  ["a month that is over", "month_over", { request: CASE }, /month .* is over/, [PARTS]],
  ["a month without a charge", "month_not_charged", { request: CASE }, /not go through/, [PARTS]],
  ["an ended partnership", "partnership_ended", { request: CASE }, /no further month/, [PARTS]],
  ["a part that is gone", "part_gone", { request: CASE }, /organisation can object/, [PARTS]],
  [
    "a part that went live",
    "part_live",
    { request: CASE, object_until: 1_800_000_000 },
    /organisation can object to it at least until/,
    [PARTS],
  ],
  [
    "a share that waits",
    "share_offered",
    { project: CASE },
    /counts once an owner/,
    [`/project-shares/${CASE}?organisation=${NORTH}`],
  ],
  [
    "a post taken off a project",
    "post_off_project",
    { post_id: POST, project: CASE },
    /took a post of the organisation off/,
    [PROJECTS],
  ],
  [
    "a story taken off a project",
    "story_off_project",
    { story_id: POST, project: CASE },
    /took a story of the organisation off/,
    [PROJECTS],
  ],
  ["support", "support_received", { payment: CASE }, /^Somebody supported the organis/, [SUPPORT]],
  ["support that went", "support_taken_back", { payment: CASE }, /went back to them/, [SUPPORT]],
  ["what no organisation gets", "followed", { account: ADA }, /this version of the app/, []],
])(
  "an entry of an organisation for %s does not speak of the reader",
  (_, kind, id, said, hrefs) => {
    const words = notificationSentence(notification(1, { kind, ...id }), NORTH, true);
    expect(en[words.sentence]).toMatch(said);
    expect(en[words.sentence]).not.toMatch(/\byou\b|\byour\b/i);
    expect(words.links.map((l) => Link.resolveHref(l.href))).toEqual(hrefs);
  },
);

it.each([
  ["draft_submitted", "Open the parts"],
  ["part_paid", "Open the parts or the partnership"],
  ["month_over", "Open the partnership"],
])("calls the page that an entry leads to what it can be: %s", (kind, label) => {
  const entry = notification(1, { kind, request: CASE });
  for (const [account, voice] of [
    [OWN, false],
    [NORTH, true],
  ] as const) {
    const { links } = notificationSentence(entry, account, voice);
    expect(links.map((link) => en[link.label])).toEqual([label]);
  }
});

it("shows an organisation its posts and the outcome of its complaints, and leaves the reader's own mark alone", async () => {
  const lodged = { lodged_at: 1_800_000_000, decided_at: 1_800_000_000, reasons: "Read again." };
  const memory = memoryApi({
    notifications: [
      notification(3, { kind: "post_commented", post_id: POST }),
      notification(2, { kind: "complaint_decided", complaint_id: COMPLAINT }),
      notification(1, { kind: "complaint_decided", complaint_id: REPORT }),
    ],
    posts: new Map([[NORTH, [textPost(POST, NORTH, "Fog over the pier.", 1_800_000_000)]]]),
    statements: [
      {
        ...{ case_id: CASE, content: { kind: "post", author: NORTH, post_id: POST } },
        ...{ outcome: "removed", reach: "platform", started_by: "report", automated: false },
        ...{ decided_at: 1_800_000_000, explanation: "A threat.", media_delisted: false },
        complaint: { state: "decided", outcome: "upheld", ...lodged, complaint_id: COMPLAINT },
      },
    ],
    reports: [
      {
        ...{ report_id: CASE, received_at: 1_800_000_000, category: "fraud" },
        collaboration_request_id: CASE,
        decision: {
          ...{ decided_at: 1_800_000_000, outcome: "no_action", automated: false },
          complaint: { state: "decided", outcome: "reversed", ...lodged, complaint_id: REPORT },
        },
      },
    ],
  });
  const { newNotifications: mark } = storesFor(memory.api);
  await mark.check();
  await renderScreens(memory.api, {
    index: () => <NotificationsScreen api={memory.api} organisation={NORTH} />,
  });
  expect(await screen.findByText(`The post: ${isolate("Fog over the pier.")}`)).toBeOnTheScreen();
  await fireEvent.press(screen.getByRole("button", { name: en["notifications.about"] }));
  expect(screen.getByText(en["notifications.voice.intro"])).toBeOnTheScreen();
  expect(screen.getByText(en["notifications.voice.work"])).toBeOnTheScreen();
  expect(screen.getByText(en["notifications.voice.complaintUpheld"])).toBeOnTheScreen();
  expect(screen.getByText(en["notifications.voice.complaintReversed"])).toBeOnTheScreen();
  expect(mark.getSnapshot()).toBe(true);
  expect(memory.requests).toEqual([
    "GET /notifications/mine",
    `GET /notifications/mine?organisation=${NORTH}`,
    expect.stringMatching(/^GET \/posts\//),
    `GET /moderation/statements?organisation=${NORTH}`,
    `GET /moderation/reports?organisation=${NORTH}`,
  ]);
});

it("marks what is new in the list of each organisation apart, by what this device showed of it", async () => {
  const storage = memoryStorage();
  const memory = memoryApi({ notifications: [removal(7)] }, { storage });
  const mark = storesFor(memory.api).newNotificationsOf(NORTH);
  await mark.check();
  expect(mark.getSnapshot()).toBe(true);
  await renderScreens(memory.api, {
    index: () => <NotificationsScreen api={memory.api} organisation={NORTH} />,
  });
  await screen.findByTestId("notification");
  expect(mark.getSnapshot()).toBe(false);
  // After a reload the device still knows, of this organisation alone.
  const later = memoryApi({ notifications: [removal(7)] }, { storage });
  const { newNotifications, newNotificationsOf } = storesFor(later.api);
  for (const each of [newNotificationsOf(NORTH), newNotificationsOf(ADA), newNotifications]) {
    await each.check();
  }
  expect(newNotificationsOf(NORTH).getSnapshot()).toBe(false);
  expect(newNotificationsOf(ADA).getSnapshot()).toBe(true);
  expect(later.requests).toEqual([
    `GET /notifications/mine?organisation=${NORTH}&newer_than=7`,
    `GET /notifications/mine?organisation=${ADA}`,
    "GET /notifications/mine",
  ]);
});

it("marks the profile tab and the link beside the gear, and asks at the start, on another tab and at the front, but not beside Explore's unsigned reads", async () => {
  const android = jest.replaceProperty(Platform, "OS", "android");
  const memory = memoryApi({ notifications: [] });
  mockApi = memory.api;
  const none = () => null;
  await renderScreens(memory.api, {
    "(tabs)/_layout": TabsLayout,
    "(tabs)/index": none,
    "(tabs)/explore": none,
    "(tabs)/create": none,
    "(tabs)/messages": none,
    "(tabs)/profile": () => <OwnProfileScreen api={memory.api} />,
  });
  const asked = () => memory.requests.filter((r) => r.startsWith("GET /notifications")).length;
  const open = (name: string) => fireEvent.press(screen.getByRole("tab", { name }));
  expect(asked()).toBe(1);
  await open(en["tabs.explore"]);
  expect(asked()).toBe(1);
  memory.world.notifications.unshift(removal(1));
  await open(en["tabs.profile"]);
  expect(asked()).toBe(2);
  expect(screen.getByRole("tab", { name: en["tabs.profileNew"] })).toBeOnTheScreen();
  expect(screen.getByTestId(/^tab-profile.*-mark$/, HIDDEN)).toBeOnTheScreen();
  const link = () =>
    within(screen.getByTestId("profile-actions")).getByRole("link", { name: /^Notifications/ });
  expect(link()).toHaveAccessibleName(en["notifications.linkNew"]);
  const [, changed] = jest.mocked(AppState.addEventListener).mock.calls.at(-1) ?? [];
  await act(async () => changed?.("active"));
  expect(asked()).toBe(3);
  await act(() => storesFor(memory.api).notifications.refresh());
  expect(screen.getByRole("tab", { name: en["tabs.profile"] })).toBeOnTheScreen();
  expect(screen.queryByTestId(/^tab-profile.*-mark$/, HIDDEN)).toBeNull();
  expect(link()).toHaveAccessibleName(en["notifications.link"]);
  mockApi = null;
  android.restore();
});

it("marks something new until the list showed it, and asks with the highest id shown", async () => {
  const memory = memoryApi({ notifications: [] });
  const { newNotifications: mark, notifications: list } = storesFor(memory.api);
  await mark.check();
  expect(mark.getSnapshot()).toBe(false);
  memory.world.notifications.unshift(removal(1));
  await mark.check();
  expect(mark.getSnapshot()).toBe(true);
  await list.refresh();
  expect(mark.getSnapshot()).toBe(false);
  await mark.check();
  expect(mark.getSnapshot()).toBe(false);
  // What lit the mark is gone when the person looks, and an answer from
  // before the look comes after it.
  memory.world.notifications.unshift(removal(2));
  await mark.check();
  expect(mark.getSnapshot()).toBe(true);
  const answer = deferred<Awaited<ReturnType<AccountApi["readNotifications"]>>>();
  memory.queue("readNotifications", answer.promise);
  const late = mark.check();
  memory.world.notifications.length = 0;
  await list.refresh();
  expect(mark.getSnapshot()).toBe(false);
  answer.resolve({ ok: true, value: { notifications: [removal(2)], nextCursor: null } });
  await late;
  expect(mark.getSnapshot()).toBe(false);
  expect(memory.requests).toEqual([
    "GET /notifications/mine",
    "GET /notifications/mine",
    "GET /notifications/mine",
    ...Array(3).fill("GET /notifications/mine?newer_than=1"),
    "GET /notifications/mine",
  ]);
});
