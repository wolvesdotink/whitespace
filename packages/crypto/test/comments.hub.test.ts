// Comments against the real hub, with the test hub's stand-in reviewer:
// a comment sent, published and read back verified by another account; a
// comment served again shown once; an abort answered; a tampered answer
// refused; a deletion; and a comment sent back, read and replaced on
// another device of its writer; and a page of many writers read whole.

import { type ApiClient, createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  deleteComment,
  fromBase64,
  fromHex,
  loadCrypto,
  readOwnComments,
  readPostComments,
  sendComment,
  systemClock,
  toBase64Url,
  toHex,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { type Account, newAccount, withSecondDevice } from "./accounts.ts";
import { startHub, stopAllHubs, type TestHub } from "./hub.ts";

let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
});

afterAll(async () => {
  await stopAllHubs();
});

/** A published text post of a new account: its id, hex. */
async function postOf(hub: TestHub): Promise<string> {
  const author = await newAccount(crypto, hub);
  const post = author.session.signPost(
    { blocks: [{ kind: "text", text: "A post to answer." }], language: "en" },
    { createdAt: systemClock() },
  );
  const published = await author.client.put("/posts/{post_id}", {
    path: { post_id: post.postIdText },
    body: post.body,
  });
  if (!published.ok) throw new Error(published.error.message);
  return post.postIdText;
}

function sign(writer: Account, postId: string, text: string) {
  return writer.session.signComment(fromHex(postId), text, {
    language: "en",
    createdAt: systemClock(),
  });
}

interface Listed {
  comments: { comment: string; comment_id: string }[];
  pinned?: { comment: string; comment_id: string } | undefined;
  directory: { key_standings: string[] };
}

/** A transport whose answers with a list of comments pass through `edit` on their way. */
function editing(path: string, edit: (list: Listed) => void): FetchFunction {
  return async (input, init) => {
    const response = await globalThis.fetch(input, init);
    if (!String(input).includes(path)) return response;
    const list: Listed = await response.json();
    edit(list);
    const headers = new Headers(response.headers);
    headers.delete("content-length");
    return new Response(JSON.stringify(list), { status: response.status, headers });
  };
}

/** A client without a signature, whose answers to the post's list pass through `edit`. */
function reader(hub: TestHub, edit: (list: Listed) => void): ApiClient {
  return createApiClient({ baseUrl: hub.url, fetch: editing("/comments/by-post/", edit) });
}

test("a comment is published and another account reads it back verified, and not a tampered copy", async () => {
  const hub = await startHub({ env: { WS_TEST_HUB_REVIEWER: "pass" } });
  const postId = await postOf(hub);
  const writer = await newAccount(crypto, hub);
  const comment = sign(writer, postId, "The light is lovely.");
  expect(await sendComment({ client: writer.client, comment })).toEqual({
    ok: true,
    state: "waiting",
  });
  // A resend of the same bytes names the same comment.
  expect(await sendComment({ client: writer.client, comment })).toMatchObject({ ok: true });

  const viewer = crypto.createViewerState(hub.rootKey);
  const client = reader(hub, () => {});
  let tries = 0;
  while (true) {
    const page = await readPostComments({ client, viewer, postId });
    if (!page.ok) throw new Error(page.error.message);
    expect(page.failed).toBe(0);
    if (page.comments.length === 1) {
      expect(page.comments[0]?.comment).toMatchObject({
        commentIdText: comment.commentIdText,
        postIdText: postId,
        accountText: writer.session.accountText,
        text: "The light is lovely.",
        language: "en",
      });
      break;
    }
    if (++tries > 100) throw new Error("the comment was not published");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }

  // The same comment served again on one page, under its own id and under
  // another, shows once; both repeats fail, under the ids the hub gave them.
  const relabelledId = comment.commentIdText.replace(/.$/, (last) => (last === "0" ? "1" : "0"));
  const twice = reader(hub, (page) => {
    const relabelled = page.comments.map((entry) => ({
      ...entry,
      comment_id: entry.comment_id.replace(/.$/, (last) => (last === "0" ? "1" : "0")),
    }));
    page.comments.push(...page.comments, ...relabelled);
  });
  const once = await readPostComments({ client: twice, viewer, postId });
  expect(
    once.ok && [once.comments.map((c) => c.comment.commentIdText), once.failed, once.failedIds],
  ).toEqual([[comment.commentIdText], 2, [relabelledId, comment.commentIdText]]);

  // Aborted while the writer's root key is fetched, the read answers the abort.
  const stop = new AbortController();
  const stopping = createApiClient({
    baseUrl: hub.url,
    fetch: (input, init) => {
      if (String(input).includes("/root-key")) stop.abort();
      return globalThis.fetch(input, init);
    },
  });
  const fresh = crypto.createViewerState(hub.rootKey);
  const stopped = await readPostComments({
    client: stopping,
    viewer: fresh,
    postId,
    signal: stop.signal,
  });
  expect(stopped).toMatchObject({ ok: false, error: { kind: "network", aborted: true } });

  // The same page with one letter of the text changed on the way.
  const change = (entry: Listed["comments"][number]) => {
    const bytes = fromBase64(entry.comment);
    const at = Buffer.from(bytes).indexOf("lovely");
    bytes[at] = "L".charCodeAt(0);
    entry.comment = toBase64Url(bytes);
  };
  const tampered = reader(hub, (page) => page.comments.forEach(change));
  const refused = await readPostComments({ client: tampered, viewer, postId });
  expect(refused).toMatchObject({
    ok: true,
    comments: [],
    failed: 1,
    failedIds: [comment.commentIdText],
  });

  // Named as pinned by a page that lists it further down, it is verified too
  // and stands beside the page's comments, not among them.
  const pinned = async (edit: (entry: Listed["comments"][number]) => void) => {
    const further = reader(hub, (page) => {
      [page.pinned] = page.comments.splice(0);
      if (page.pinned) edit(page.pinned);
    });
    const page = await readPostComments({ client: further, viewer, postId });
    if (!page.ok) throw new Error(page.error.message);
    return [page.comments, page.pinned?.comment.commentIdText, page.failed];
  };
  expect(await pinned(() => {})).toEqual([[], comment.commentIdText, 0]);
  expect(await pinned(change)).toEqual([[], undefined, 1]);

  // Deleted, the comment leaves the list.
  const id = comment.commentIdText;
  expect(await deleteComment({ client: writer.client, commentId: id })).toEqual({ ok: true });
  expect(await readPostComments({ client, viewer, postId })).toMatchObject({
    ok: true,
    comments: [],
    failed: 0,
  });
});

test("a page of 8 comments of 8 writers shows them all to readers who come at once", async () => {
  const hub = await startHub({ env: { WS_TEST_HUB_REVIEWER: "pass" } });
  const postId = await postOf(hub);
  const send = async () => {
    const writer = await newAccount(crypto, hub);
    const comment = sign(writer, postId, "Me too.");
    expect(await sendComment({ client: writer.client, comment })).toMatchObject({ ok: true });
    return comment.commentIdText;
  };
  const sent = await Promise.all(Array.from({ length: 8 }, send));
  const plain = createApiClient({ baseUrl: hub.url });
  let tries = 0;
  while (true) {
    const list = await plain.get("/comments/by-post/{post_id}", { path: { post_id: postId } });
    if (list.ok && list.data.comments.length === sent.length) break;
    if (++tries > 100) throw new Error("the comments were not published");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }

  const read = async () => {
    let open = 0;
    let most = 0;
    const client = createApiClient({
      baseUrl: hub.url,
      fetch: async (input, init) => {
        if (!String(input).includes("/root-key")) return globalThis.fetch(input, init);
        most = Math.max(most, ++open);
        return globalThis.fetch(input, init).finally(() => open--);
      },
    });
    const page = await readPostComments({
      client,
      viewer: crypto.createViewerState(hub.rootKey),
      postId,
    });
    if (!page.ok) throw new Error(page.error.message);
    expect(page.failedIds).toEqual([]);
    expect(page.comments.map((c) => c.comment.commentIdText).sort()).toEqual([...sent].sort());
    // Fewer than the hub looks up at once, so a reader leaves room for another.
    expect(most).toBeLessThan(4);
  };
  await Promise.all([read(), read()]);
});

test("a comment sent back shows with its reason on another device of its writer, which replaces it", async () => {
  const hub = await startHub({ env: { WS_TEST_HUB_REVIEWER: "rephrase" } });
  const postId = await postOf(hub);
  const { first: phone, second: writer, viewer } = await withSecondDevice(crypto, hub);
  const first = sign(phone, postId, "Nobody asked.");
  expect(await sendComment({ client: phone.client, comment: first })).toMatchObject({ ok: true });
  const mine = { client: writer.client, viewer, account: writer.session.accountText };

  let tries = 0;
  while (true) {
    const page = await readOwnComments(mine);
    if (!page.ok) throw new Error(page.error.message);
    if (page.comments[0]?.state === "rephrase") {
      expect(page).toMatchObject({ failed: 0, nextCursor: null });
      expect(page.comments).toHaveLength(1);
      expect(page.comments[0]).toMatchObject({
        reason: "mockery",
        replaces: null,
        comment: { commentIdText: first.commentIdText, text: "Nobody asked.", receivedAt: null },
      });
      break;
    }
    if (++tries > 100) throw new Error("the comment was not sent back");
    await new Promise((resolve) => setTimeout(resolve, 100));
  }

  const second = sign(writer, postId, "I see it differently.");
  const sent = await sendComment({
    client: writer.client,
    comment: second,
    replaces: first.commentIdText,
  });
  expect(sent).toMatchObject({ ok: true });
  const page = await readOwnComments(mine);
  expect(page).toMatchObject({ ok: true, failed: 0 });
  expect(page.ok && page.comments.map((own) => [own.comment.text, own.replaces])).toEqual([
    ["I see it differently.", first.commentIdText],
  ]);
  const signedBy = async (device: typeof writer) => {
    const page = await readOwnComments({ ...mine, device: toHex(device.session.deviceKeyId) });
    return page.ok && page.comments.map((own) => own.comment.text);
  };
  expect(await signedBy(writer)).toEqual(["I see it differently."]);
  expect(await signedBy(phone)).toEqual([]);

  // The writer's list as the hub might change it: a comment that names the
  // account, by a key its root key never certified, and the id of another
  // comment beside this one's bytes.
  const other = crypto.generateSession(writer.session.account, hub.rootKey);
  const forged = other.signComment(fromHex(postId), "Not from this account.", {
    createdAt: systemClock(),
  });
  const edits: [string, (entry: Listed["comments"][number]) => void][] = [
    [
      "an uncertified key",
      (entry) => {
        entry.comment = toBase64Url(forged.envelope);
        entry.comment_id = forged.commentIdText;
      },
    ],
    [
      "another id",
      (entry) => {
        entry.comment_id = first.commentIdText;
      },
    ],
  ];
  const read = (edit: (list: Listed) => void, by?: typeof writer) => {
    const client = createApiClient({
      baseUrl: hub.url,
      signer: writer.session.signer(),
      allowCleartextSigning: true,
      fetch: editing("/comments/mine", edit),
    });
    const device = by && { device: toHex(by.session.deviceKeyId) };
    return readOwnComments({ ...mine, client, ...device });
  };
  for (const [label, edit] of edits) {
    const page = await read((list) => list.comments.forEach(edit));
    expect([label, page]).toMatchObject([label, { ok: true, comments: [], failed: 1 }]);
  }
  // What one device signed, listed as the work of another.
  let signed: Listed | undefined;
  expect(await read((list) => (signed = list), writer)).toMatchObject({ failed: 0 });
  const passedOff = await read((list) => Object.assign(list, signed), phone);
  expect(passedOff).toMatchObject({ ok: true, comments: [], failed: 1 });
  // A standing that does not decode leaves the comments of other keys readable.
  const beside = await read((list) => list.directory.key_standings.push("not base64!"));
  expect(beside).toMatchObject({ ok: true, failed: 0, comments: [{ state: expect.any(String) }] });
});
