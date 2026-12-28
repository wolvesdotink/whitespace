// The session's comments against the real hub, with its stand-in reviewer:
// the account's own comment, signed and sent by the session, verifies
// against the root key this device holds, and the hub is never asked for
// that key; a comment the reviewer sends back shows among the account's
// own comments with its reason, and its text if a decision removed it. Run with `pnpm test:hub`.

import type { FetchFunction } from "@whitespace/api-client";
import { startHub, stopAllHubs } from "@whitespace/crypto/test-hub";
import { type AccountApi, SessionController } from "../session/controller";
import { nodeFetch } from "../testing/nodeFetch";
import { publishText } from "../testing/publish";
import { environmentFor, newDevice } from "../testing/session";

afterAll(async () => {
  await stopAllHubs();
});

/** A signed-in session against a hub whose reviewer gives `verdict`, and a comment it sent on its own post. */
async function commented(verdict: "pass" | "rephrase", fetch: FetchFunction = nodeFetch) {
  const hub = await startHub({ env: { WS_TEST_HUB_REVIEWER: verdict } });
  const device = newDevice();
  const start = async () => {
    const controller = new SessionController(
      environmentFor(device, { fetch, hubRootKey: hub.rootKey, baseUrl: hub.url }),
    );
    await controller.start();
    return controller;
  };
  const controller = await start();
  await controller.create();
  const state = controller.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  const api: AccountApi = state.api;
  const postId = await publishText(api, "A post to answer.");
  const signed = api.signComment(postId, "Answering myself.", "en");
  if (!signed.ok) throw new Error(signed.problem.kind);
  const signal = new AbortController().signal;
  expect(await api.sendComment(signed.comment)).toEqual({ ok: true, value: "waiting" });
  // A lost answer: the same signed bytes name the same comment.
  expect(await api.sendComment(signed.comment)).toMatchObject({ ok: true });
  return { api, postId, comment: signed.comment, signal, start };
}

it("verifies the account's own comment with the root key it holds, without asking the hub for it", async () => {
  const paths: string[] = [];
  // The hub marks what was written in a private project, which no post here is in.
  const recording: FetchFunction = async (input, init) => {
    const { pathname } = new URL(input);
    paths.push(pathname);
    const answer = await nodeFetch(input, init);
    if (!pathname.startsWith("/comments/by-post/")) return answer;
    const page: { comments: object[] } = await answer.json();
    const comments = page.comments.map((entry) => ({ ...entry, members_only: true }));
    return Response.json({ ...page, comments });
  };
  const { api, postId, comment, signal, start } = await commented("pass", recording);

  let tries = 0;
  while (true) {
    const page = await api.readComments(postId, null, signal);
    if (!page.ok || page.value === null) throw new Error("the comments did not read");
    if (page.value.comments.length > 0) {
      expect(page.value).toMatchObject({
        comments: [
          {
            id: comment.commentIdText,
            writer: api.account,
            text: "Answering myself.",
            membersOnly: true,
          },
        ],
        failed: false,
        nextCursor: null,
      });
      break;
    }
    if (++tries > 100) throw new Error("the comment was not published");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  // By its id too, for a list whose pages read so far do not hold it.
  const { commentIdText: id } = comment;
  const published = { ok: true, value: { id, text: "Answering myself." } };
  expect(await api.readPublishedComment(id, signal)).toEqual(published);
  // Also where the hub's directory signs with a key this app has not seen yet, as after its start.
  const again = (await start()).getState();
  if (again.status !== "signed_in") throw new Error(again.status);
  expect(await again.api.readPublishedComment(id, signal)).toEqual(published);
  expect(paths.filter((path) => path.endsWith("/root-key"))).toEqual([]);
  expect(await api.deleteComment(id)).toEqual({ ok: true, value: null });
  expect(await api.readPublishedComment(id, signal)).toEqual({ ok: true, value: null });
});

it("lists a comment the reviewer sent back among the account's own, with its reason, and as removed only when it is the one asked for", async () => {
  // No moderator acts here: the hub's answer about a removed comment is
  // made of its answer about the account's own, with the bytes `removed`.
  let listed = { comments: [{ comment: "" }], directory: {} };
  let removed = (signed: string): string => signed;
  const { api, postId, comment, signal } = await commented("rephrase", async (input, init) => {
    const { pathname } = new URL(input);
    if (pathname.startsWith("/comments/withheld/")) {
      const [entry] = listed.comments;
      return Response.json({
        ...entry,
        comment: removed(entry?.comment ?? ""),
        directory: listed.directory,
      });
    }
    const answer = await nodeFetch(input, init);
    if (pathname === "/comments/mine") listed = await answer.clone().json();
    return answer;
  });
  let tries = 0;
  while (true) {
    const own = await api.readOwnComments(postId, signal);
    if (!own.ok) throw new Error(own.problem.kind);
    expect(own.value.comments).toHaveLength(1);
    if (own.value.comments[0]?.state !== "waiting") {
      expect(own.value).toEqual({
        comments: [
          {
            id: comment.commentIdText,
            text: "Answering myself.",
            state: "rephrase",
            reason: "mockery",
            appeal: null,
          },
        ],
        failed: false,
      });
      break;
    }
    if (++tries > 100) throw new Error("the comment was not reviewed");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  expect(await api.readPublishedComment(comment.commentIdText, signal)).toEqual({
    ok: true,
    value: null,
  });
  const asked = (id: string) => api.readWithheldComment(id);
  expect(await asked(comment.commentIdText)).toEqual({
    ok: true,
    value: { kind: "text", text: "Answering myself.", language: "en" },
  });
  const other = api.signComment(postId, "Something else.", "en");
  if (!other.ok) throw new Error(other.problem.kind);
  const unverified = { ok: true, value: { kind: "unverified" } };
  expect(await asked(other.comment.commentIdText)).toEqual(unverified);
  removed = (signed) => signed.slice(0, -8);
  expect(await asked(comment.commentIdText)).toEqual(unverified);
  expect(await asked("not an id")).toEqual({ ok: true, value: null });
  // Another post's list holds none of it.
  expect(await api.readOwnComments(await publishText(api, "Another post."), signal)).toEqual({
    ok: true,
    value: { comments: [], failed: false },
  });
  expect(await api.deleteComment(comment.commentIdText)).toEqual({ ok: true, value: null });
  expect(await api.readOwnComments(postId, signal)).toEqual({
    ok: true,
    value: { comments: [], failed: false },
  });
});

it("refuses a send as the author sets who can comment, says so in the list, and takes it once everyone can", async () => {
  const { api, postId, signal } = await commented("pass");
  const from = async () => {
    const page = await api.readComments(postId, null, signal);
    return page.ok ? page.value?.commentsFrom : page.problem;
  };
  expect(await api.setCommentsFrom(postId, "followers")).toEqual({ ok: true, value: "done" });
  expect(await from()).toBe("followers");
  expect(await api.setCommentsFrom(postId, "nobody")).toEqual({ ok: true, value: "done" });
  // A writer's send is refused.
  const signed = api.signComment(postId, "After closing.", "en");
  if (!signed.ok) throw new Error(signed.problem.kind);
  const refused = await api.sendComment(signed.comment);
  expect(refused).toEqual({ ok: false, problem: { kind: "comments_closed" } });
  expect(await from()).toBe("nobody");
  expect(await api.setCommentsFrom(postId, "everyone")).toEqual({ ok: true, value: "done" });
  // A send is taken.
  const taken = await api.sendComment(signed.comment);
  expect(taken).toMatchObject({ ok: true });
});

it("replaces a comment the reviewer sent back, and the retry of a lost answer ends as a sent comment", async () => {
  const { api, postId, comment, signal } = await commented("rephrase");
  let tries = 0;
  while (true) {
    const own = await api.readOwnComments(postId, signal);
    if (!own.ok) throw new Error(own.problem.kind);
    if (own.value.comments[0]?.state === "rephrase") break;
    if (++tries > 100) throw new Error("the comment was not sent back");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  const replacement = api.signComment(postId, "A kinder answer.", "en");
  if (!replacement.ok) throw new Error(replacement.problem.kind);
  const first = await api.sendComment(replacement.comment, comment.commentIdText);
  expect(first).toEqual({ ok: true, value: "waiting" });
  // The old comment is now deleted; the new one waits.
  const own = await api.readOwnComments(postId, signal);
  expect(own.ok && own.value.comments.map((c) => c.id)).toEqual([
    replacement.comment.commentIdText,
  ]);
  // A lost answer: the same signed comment with the same replaces.
  // The hub finds the comment it already holds (the `earlier` check in
  // the store's send path) and answers with it.
  const retry = await api.sendComment(replacement.comment, comment.commentIdText);
  expect(retry).toMatchObject({ ok: true });
});
