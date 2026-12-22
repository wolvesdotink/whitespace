// Stories against the real hub: a text story published, read back verified
// by a viewer, refused when the answer was tampered with, shown once when
// served twice, left out once it ended by the viewer's clock, and gone
// once deleted; and the story row, which names a followed account with a
// live story and not one without.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  createAccount,
  deleteStory,
  fromBase64,
  loadCrypto,
  MemorySecretStore,
  publishStory,
  readAccountStories,
  readFollowedStories,
  systemClock,
  toBase64Url,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { startHub, stopAllHubs } from "./hub.ts";

let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
});

afterAll(async () => {
  await stopAllHubs();
});

interface Listed {
  stories: { story: string; story_id: string }[];
}

/** A transport whose answers pass through `edit` on their way. */
function editing(edit: (list: Listed) => void): FetchFunction {
  return async (input, init) => {
    const response = await globalThis.fetch(input, init);
    const list: Listed = await response.json();
    edit(list);
    const headers = new Headers(response.headers);
    headers.delete("content-length");
    return new Response(JSON.stringify(list), { status: response.status, headers });
  };
}

/** Flips the last signature byte of every story. */
function tamper(list: Listed) {
  for (const entry of list.stories) {
    const bytes = fromBase64(entry.story);
    bytes[bytes.length - 1] = (bytes[bytes.length - 1] ?? 0) ^ 1;
    entry.story = toBase64Url(bytes);
  }
}

test("a text story is published, read back verified and once, refused when tampered with, left out once it ended, and gone once deleted", async () => {
  const hub = await startHub();
  const created = await createAccount(crypto, {
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const { session, client } = created;
  const story = session.signStory("Off to the lake.", { language: "en", createdAt: systemClock() });
  expect(await publishStory({ client, story })).toEqual({ ok: true });
  // A resend of the same bytes converges.
  expect(await publishStory({ client, story })).toEqual({ ok: true });

  const account = session.accountText;
  const viewer = crypto.createViewerState(hub.rootKey);
  const reader = createApiClient({ baseUrl: hub.url });
  const read = await readAccountStories({ client: reader, viewer, account });
  if (!read.ok) throw new Error(read.error.message);
  expect(read.failed).toBe(0);
  expect(read.delisted).toBe(0);
  expect(read.stories).toHaveLength(1);
  const shown = read.stories[0];
  if (shown === undefined) throw new Error("no story");
  expect(shown.story).toMatchObject({
    storyIdText: story.storyIdText,
    accountText: account,
    content: { kind: "text", text: "Off to the lake." },
    language: "en",
    paidPartnership: false,
  });
  expect(shown && shown.story.expiresAt - shown.story.publishedAt).toBe(86_400);

  const through = (edit: (list: Listed) => void) =>
    createApiClient({ baseUrl: hub.url, fetch: editing(edit) });
  const tampered = await readAccountStories({ client: through(tamper), viewer, account });
  expect(tampered).toEqual({ ok: true, stories: [], failed: 1, delisted: 0 });
  // A story served again, under its own id and under another, shows once;
  // both repeats fail.
  const twice = await readAccountStories({
    client: through((list) => {
      const relabelled = list.stories.map((entry) => ({
        ...entry,
        story_id: entry.story_id.replace(/.$/, (last) => (last === "0" ? "1" : "0")),
      }));
      list.stories.push(...list.stories, ...relabelled);
    }),
    viewer,
    account,
  });
  expect(twice.ok && [twice.stories.length, twice.failed, twice.delisted]).toEqual([1, 2, 0]);
  // A viewer whose clock reached the end leaves the story out, and does
  // not count it against the hub.
  const late = crypto.createViewerState(hub.rootKey, () => unixSeconds(systemClock() + 86_400));
  expect(await readAccountStories({ client: reader, viewer: late, account })).toEqual({
    ok: true,
    stories: [],
    failed: 0,
    delisted: 0,
  });

  expect(await deleteStory({ client, storyId: story.storyIdText })).toEqual({ ok: true });
  expect(await readAccountStories({ client: reader, viewer, account })).toEqual({
    ok: true,
    stories: [],
    failed: 0,
    delisted: 0,
  });
});

test("the story row names a followed account with a live story, and not a followed one without", async () => {
  const hub = await startHub();
  const account = async () => {
    const created = await createAccount(crypto, {
      baseUrl: hub.url,
      hubRootKey: hub.rootKey,
      store: new MemorySecretStore(),
      allowCleartextSigning: true,
    });
    if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
    return created;
  };
  const [reader, teller, quiet] = [await account(), await account(), await account()];
  for (const followed of [teller, quiet]) {
    const answer = await reader.client.put("/social/following/{account}", {
      path: { account: followed.session.accountText },
    });
    if (!answer.ok) throw new Error(answer.error.message);
  }
  const story = teller.session.signStory("Rain on the roof.", { createdAt: systemClock() });
  expect(await publishStory({ client: teller.client, story })).toEqual({ ok: true });

  expect(await readFollowedStories({ client: reader.client })).toEqual({
    ok: true,
    accounts: [{ account: teller.session.accountText, newestStoryId: story.storyIdText }],
  });
});
