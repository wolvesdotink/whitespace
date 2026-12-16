// The hub's refusals of following and posting, as the sentences a person
// reads. Each case goes through the API client, as the app reads answers.

import { createApiClient } from "@whitespace/api-client";
import { MESSAGES } from "@whitespace/i18n";
import {
  messageOf,
  POST_TEXT_CODES,
  type ProblemContext,
  problemOf,
  problemOfSigning,
} from "../session/problems";
import { problem } from "../testing/fakeHub";

/** What `problemOf` makes of the hub answering `status` with `code`. */
async function refusal(status: number, code: string, context?: ProblemContext) {
  const answer = problem(status, code);
  const hub = createApiClient({
    baseUrl: "https://hub.example",
    fetch: async () =>
      new Response(JSON.stringify(answer.body), {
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

  it("reads the client core's refusal before anything is sent", () => {
    const refused = Object.assign(new Error("text"), {
      name: "CryptoError",
      code: "cluster_too_long",
    });
    expect(problemOfSigning(refused)).toEqual({ kind: "post_text", code: "cluster_too_long" });
    const tooBig = Object.assign(new Error("text"), { name: "CryptoError", code: "over_limit" });
    expect(problemOfSigning(tooBig)).toEqual({ kind: "post_text", code: "too_long" });
    expect(problemOfSigning(new Error("other"))).toEqual({ kind: "unexpected" });
  });

  it("has a German sentence for each refusal of the text", () => {
    for (const code of POST_TEXT_CODES) {
      const { id } = messageOf({ kind: "post_text", code });
      expect(MESSAGES.de[id]).not.toBe("");
      expect(MESSAGES.de[id]).not.toBe(MESSAGES.en[id]);
    }
  });
});
