// The hub's refusals of following, posting, commenting, complaining and reporting, as the
// sentences a person reads. Each case goes through the API client, as the
// app reads answers.

import { createApiClient, organisationProblemCodes } from "@whitespace/api-client";
import type { MediaStoryRefusalCode } from "@whitespace/crypto";
import { MESSAGES } from "@whitespace/i18n";
import { problemOfApproved, problemOfMediaStory, problemOfRetry } from "../compose/refusals";
import {
  messageOf,
  POST_TEXT_CODES,
  type Problem,
  type ProblemContext,
  problemOf,
} from "../session/problems";
import { problem } from "../testing/fakeHub";

/** What `problemOf` makes of the hub answering `status` with `code`. */
async function refusal(
  status: number,
  code: string,
  context?: ProblemContext,
  pointer?: string,
  until?: number,
) {
  const answer = problem(status, code, pointer);
  const hub = createApiClient({
    baseUrl: "https://hub.example",
    fetch: async () =>
      new Response(JSON.stringify(until === undefined ? answer.body : { code, until }), {
        status,
        headers: { "Content-Type": "application/problem+json" },
      }),
  });
  // The route does not matter here: every route reads a refusal alike.
  const read = await hub.get("/profiles/{handle}", { path: { handle: "quill" } });
  if (read.ok) throw new Error("expected a refusal");
  return problemOf(read.error, context);
}

const sentence = (found: Parameters<typeof messageOf>[0]) => MESSAGES.en[messageOf(found).id];

describe("following", () => {
  it("says that the following limit is reached", async () => {
    const found = await refusal(409, "following_limit_reached", "signed");
    expect(found).toEqual({ kind: "following_limit" });
    expect(sentence(found)).toBe(MESSAGES.en["problem.followingLimit"]);
  });

  it("says that the account no longer exists", async () => {
    expect(await refusal(410, "account_deleted", "signed")).toEqual({ kind: "account_deleted" });
  });

  it.each([
    ["like a post", "like_not_allowed", "Your account cannot like this post."],
    ["follow another", "follow_not_allowed", "Your account cannot follow this page."],
  ])("says that the account cannot %s, and nothing of a block", async (_, code, words) => {
    expect(sentence(await refusal(409, code, "signed"))).toBe(words);
  });

  it("says that the block limit is reached", async () => {
    const found = await refusal(409, "block_limit_reached", "signed");
    expect(found).toEqual({ kind: "block_limit" });
    expect(sentence(found)).toBe(MESSAGES.en["problem.blockLimit"]);
  });
});

it.each([
  ["a page that is not public any more", 404, "page_not_found", "signed", "follow.pageGone"],
  [
    "a page that takes no post of the account",
    404,
    "page_not_found",
    "place",
    "places.error.member",
  ],
  ["a page of others", 404, "page_not_found", "take_off", "pagePost.notAllowed"],
  [
    "a story in a project of others",
    404,
    "page_not_found",
    "take_story_off",
    "stories.project.notAllowed",
  ],
  ["an organisation without a public page", 409, "page_not_public", "place", "places.error.public"],
  ["a project that went public", 409, "project_public", "place", "places.error.nowPublic"],
  ["a hub that publishes no project", 403, "projects_closed", "project", "projects.error.closed"],
  ["a project that is public", 409, "project_public", "project", "projects.error.public"],
  ["a topic a moderator took off", 409, "topic_removed", "signed", "problem.topicRemoved"],
  ["a place a moderator took off", 409, "area_removed", "signed", "problem.areaRemoved"],
] as const)("has words for %s", async (_, status, code, context, words) => {
  expect(sentence(await refusal(status, code, context))).toBe(MESSAGES.en[words]);
});

it("says from when on a project takes a paid part", async () => {
  const found = await refusal(409, "project_opens_later", "place", undefined, 1_800_000_000);
  expect(messageOf(found)).toEqual({
    id: "places.error.opensLater",
    values: { date: new Date(1_800_000_000_000) },
  });
});

it("reads a refusal of an invitation only from a 403", async () => {
  const over = { kind: "invitation", why: "over" };
  expect(await refusal(403, "invitation_over")).toEqual(over);
  expect(await refusal(409, "invitation_over")).toEqual({ kind: "refused" });
});

it("says that an account shows what it publishes only to people who are signed in", async () => {
  const found = await refusal(401, "sign_in_required");
  expect(sentence(found)).toBe(MESSAGES.en["problem.signInRequired"]);
});

it("says that the account is closed", async () => {
  const found = await refusal(403, "account_closed", "signed");
  expect(sentence(found)).toBe(MESSAGES.en["problem.accountClosed"]);
});

it("names the block of this device in the refusal of a request", async () => {
  const found = await refusal(403, "device_paused", "signed");
  expect(sentence(found)).toBe(MESSAGES.en["problem.devicePaused"]);
});

it("says until when the account is suspended, on a screen that knows nothing of it", async () => {
  const found = await refusal(403, "account_suspended", "signed", undefined, 1_767_225_600);
  expect(messageOf(found)).toEqual({
    id: "problem.accountSuspendedUntil",
    values: { date: new Date(Date.UTC(2026, 0, 1)) },
  });
});

describe("posting", () => {
  it.each(POST_TEXT_CODES)("turns the hub's 422 %s into a sentence at the field", async (code) => {
    const found = await refusal(422, code, "post");
    expect(found).toEqual({ kind: "post_text", code });
    expect(messageOf(found).id).toMatch(/^compose\.error\./);
  });

  it("does not read a post code outside a post", async () => {
    expect(await refusal(422, "not_normalized", "signed")).toEqual({ kind: "refused" });
  });

  it.each([401, 403])(
    "sends a device whose key the hub refused (%i) to sign out",
    async (status) => {
      expect(await refusal(status, "wrong_signer", "post")).toEqual({
        kind: "device_not_accepted",
      });
    },
  );

  it("says that a post id the hub deleted was published once", async () => {
    const found = await refusal(409, "post_deleted", "post");
    expect(found).toEqual({ kind: "post_deleted" });
    expect(sentence(found)).toBe(MESSAGES.en["problem.postDeleted"]);
  });
});

describe("commenting", () => {
  it.each<[number, string, Parameters<typeof messageOf>[0]]>([
    [422, "too_long", { kind: "comment_text", code: "too_long" }],
    [422, "invalid_characters", { kind: "comment_text", code: "invalid_characters" }],
    [422, "not_normalized", { kind: "comment_text", code: "not_normalized" }],
    [422, "invalid_format", { kind: "comment_text", code: "invalid_format" }],
    [422, "cluster_too_long", { kind: "comment_text", code: "cluster_too_long" }],
    [409, "too_many_waiting", { kind: "too_many_waiting" }],
    [409, "not_replaceable", { kind: "not_replaceable" }],
    [404, "comment_not_found", { kind: "not_replaceable" }],
    [409, "comment_deleted", { kind: "comment_deleted" }],
    [409, "comment_not_allowed", { kind: "comment_not_allowed" }],
    [401, "wrong_signer", { kind: "device_not_accepted" }],
    [403, "wrong_signer", { kind: "device_not_accepted" }],
  ])("reads the hub's %i %s to a comment", async (status, code, expected) => {
    const found = await refusal(status, code, "comment");
    expect(found).toEqual(expected);
    expect(MESSAGES.de[messageOf(found).id]).not.toBe(sentence(found));
  });
});

describe("publishing a story", () => {
  it.each<[number, string, Problem]>([
    ...POST_TEXT_CODES.map((code): [number, string, Problem] => [
      422,
      code,
      { kind: "story_text", code },
    ]),
    [422, "expired", { kind: "story_stale" }],
    [422, "not_yet_valid", { kind: "story_stale" }],
    [401, "expired", { kind: "clock" }],
    [401, "wrong_signer", { kind: "device_not_accepted" }],
    [403, "wrong_signer", { kind: "device_not_accepted" }],
    [410, "account_deleted", { kind: "account_deleted" }],
    [429, "rate_limited", { kind: "rate_limited" }],
    [503, "busy", { kind: "server" }],
    [403, "wrong_account", { kind: "voice", why: "role" }],
    [404, "organisation_not_found", { kind: "voice", why: "role" }],
    [409, "page_not_public", { kind: "voice", why: "not_public" }],
    [400, "a_code_the_app_does_not_know", { kind: "refused" }],
  ])("reads the hub's %i %s to a story", async (status, code, expected) => {
    const found = await refusal(status, code, "story");
    expect(found).toEqual(expected);
    expect(MESSAGES.de[messageOf(found).id]).not.toBe(sentence(found));
  });
});

describe("publishing a photo story", () => {
  it.each<[MediaStoryRefusalCode, Problem]>([
    ["invalid_characters", { kind: "story_text", code: "invalid_characters" }],
    ["image_location_metadata", { kind: "story_photo", fault: "metadata" }],
    ["image_malformed", { kind: "story_photo", fault: "unreadable" }],
    ["image_over_limit", { kind: "story_photo", fault: "too_large" }],
    ["aspect_mismatch", { kind: "story_photo", fault: "shape" }],
    ["storage_full", { kind: "story_photo", fault: "no_room" }],
    ["objects_missing", { kind: "photos_not_kept" }],
    ["size_mismatch", { kind: "photos_not_kept" }],
    ["hash_mismatch", { kind: "photos_not_kept" }],
    ["node_unreachable", { kind: "node_unreachable" }],
    ["node_refused", { kind: "node_refused" }],
    ["node_full", { kind: "node_full" }],
    ["node_photos_only", { kind: "node_photos_only" }],
    ["expired", { kind: "story_stale" }],
    ["story_deleted", { kind: "story_over" }],
    ["device_clock", { kind: "clock" }],
    ["device_not_accepted", { kind: "device_not_accepted" }],
    ["account_deleted", { kind: "account_deleted" }],
    ["delisted", { kind: "refused" }],
    ["device_paused", { kind: "device_paused" }],
    ["bytes_altered", { kind: "bytes_altered" }],
    ["unknown_source", { kind: "unexpected" }],
    ["voice_key_ended", { kind: "voice", why: "key" }],
    ["page_not_public", { kind: "voice", why: "not_public" }],
  ])("reads the refusal %s to a sentence about a story", (code, expected) => {
    const found = problemOfMediaStory(code, false, "photo");
    expect(found).toEqual(expected);
    // The composer's sentences speak of a post, its frame and its other photos.
    expect(sentence(found)).not.toMatch(/this post|the rest|choose the frame/i);
  });

  it("tells a full computer of one's own from a silent one", () => {
    expect(problemOfRetry("node_full")).toEqual({ kind: "node_full" });
    expect(problemOfRetry("node_slow")).toEqual({ kind: "node_unreachable" });
  });

  it.each<[MediaStoryRefusalCode, string]>([
    ["video_too_long", "refused"],
    ["image_malformed", "refused"],
    ["upload_too_slow", "too_slow"],
    ["upload_without_parts", "no_parts"],
    ["storage_full", "no_room"],
    ["unsupported_block", "not_yet"],
  ])("reads the refusal %s of a video story as %s", (code, fault) => {
    expect(problemOfMediaStory(code, false, "video")).toEqual({ kind: "story_video", fault });
  });

  it("says of an approved draft whose files are gone that it takes another one", () => {
    for (const code of ["objects_missing", "unsupported_location"] as const)
      expect(sentence(problemOfApproved(code, "video"))).toMatch(/Submit another one/);
    expect(problemOfApproved("delisted", "photo")).toEqual({ kind: "refused" });
  });

  it("reads expired of a story the core still holds as one that is over", () => {
    expect(problemOfMediaStory("expired", true, "photo")).toEqual({ kind: "story_over" });
  });
});

describe("complaining", () => {
  it.each<[number, string, string | undefined, Problem]>([
    [422, "invalid_complaint", "/explanation", { kind: "complaint_text" }],
    [422, "invalid_complaint", undefined, { kind: "refused" }],
    [404, "decision_not_found", undefined, { kind: "decision_gone" }],
    [409, "decision_taken_back", undefined, { kind: "decision_gone" }],
    [410, "account_deleted", undefined, { kind: "account_deleted" }],
    [401, "wrong_signer", undefined, { kind: "device_not_accepted" }],
    [429, "rate_limited", undefined, { kind: "rate_limited" }],
  ])(
    "reads the hub's %i %s (pointer %s) to a complaint",
    async (status, code, pointer, expected) => {
      const found = await refusal(status, code, "complaint", pointer);
      expect(found).toEqual(expected);
      expect(MESSAGES.de[messageOf(found).id]).not.toBe(sentence(found));
    },
  );

  it("does not read a complaint code outside a complaint", async () => {
    expect(await refusal(404, "decision_not_found", "signed")).toEqual({ kind: "refused" });
  });
});

describe("reporting", () => {
  it.each<[number, string, string | undefined, Problem]>([
    [422, "invalid_report", "/explanation", { kind: "report_field", field: "explanation" }],
    [422, "invalid_report", "/good_faith", { kind: "report_field", field: "good_faith" }],
    [422, "invalid_report", "/name", { kind: "report_field", field: "name" }],
    [422, "invalid_report", "/email", { kind: "report_field", field: "email" }],
    [422, "invalid_report", "/messages/3", { kind: "report_field", field: "messages" }],
    [413, "payload_too_large", undefined, { kind: "report_field", field: "messages" }],
    [422, "invalid_report", undefined, { kind: "refused" }],
    [404, "post_not_found", undefined, { kind: "post_gone" }],
    [404, "comment_not_found", undefined, { kind: "comment_gone" }],
    [404, "story_not_found", undefined, { kind: "story_gone" }],
    [404, "organisation_not_found", undefined, { kind: "organisation_gone" }],
    [404, "project_not_found", undefined, { kind: "project_gone" }],
    [404, "request_not_found", undefined, { kind: "request_gone" }],
    [404, "conversation_not_found", undefined, { kind: "conversation_gone" }],
    [410, "account_deleted", undefined, { kind: "account_deleted" }],
    [403, "reports_set_aside", undefined, { kind: "reports_set_aside" }],
    [401, "wrong_signer", undefined, { kind: "device_not_accepted" }],
    [429, "rate_limited", undefined, { kind: "rate_limited" }],
  ])("reads the hub's %i %s (pointer %s) to a report", async (status, code, pointer, expected) => {
    const found = await refusal(status, code, "report", pointer);
    expect(found).toEqual(expected);
    expect(MESSAGES.de[messageOf(found).id]).not.toBe(sentence(found));
  });
});

describe("verifying an organisation", () => {
  const codes = organisationProblemCodes.filter((code) =>
    /^(website|legal|invalid_(legal|web))/.test(code),
  );

  it("says for each refusal what to correct, in a sentence of its own", async () => {
    const said = await Promise.all(
      codes.map(async (code) => {
        // The hub sends this one as a 503, which otherwise reads as a hub that failed.
        const found = await refusal(
          code === "website_check_busy" ? 503 : 422,
          code,
          "organisation",
        );
        expect(found).toEqual({ kind: "organisation", code });
        return sentence(found);
      }),
    );
    expect(codes).toContain("website_file_wrong");
    expect(new Set(said).size).toBe(codes.length);
  });
});

it("says what a new device may not do to an organisation or a project, not to an account", async () => {
  const organisation = await refusal(403, "device_too_new", "organisation");
  expect(sentence(organisation)).toBe(MESSAGES.en["organisations.error.deviceTooNew"]);
  const project = await refusal(403, "device_too_new", "project");
  expect(sentence(project)).toBe(MESSAGES.en["projects.error.deviceTooNew"]);
});

it("says that an organisation can have no further main key", async () => {
  const over = await refusal(409, "root_key_changes_over", "organisation");
  expect(sentence(over)).toBe(MESSAGES.en["organisations.error.keyChangesOver"]);
});

it("says why a request to work together was not answered", async () => {
  const gone = await refusal(404, "request_not_found", "collaboration");
  expect(sentence(gone)).toBe(MESSAGES.en["collaborations.error.gone"]);
  const answered = await refusal(409, "request_answered", "collaboration");
  expect(sentence(answered)).toBe(MESSAGES.en["collaborations.error.answered"]);
  const removed = await refusal(409, "request_removed", "collaboration");
  expect(sentence(removed)).toBe(MESSAGES.en["collaborations.error.removed"]);
  const other = await refusal(401, "wrong_signer", "collaboration");
  expect(other).toEqual({ kind: "device_not_accepted" });
});
