// Stories against the real hub: a text story published, read back verified
// by a viewer, refused when the answer was tampered with, and gone once
// deleted.

import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  createAccount,
  deleteStory,
  fromBase64,
  loadCrypto,
  MemorySecretStore,
  publishStory,
  readAccountStories,
  systemClock,
  toBase64Url,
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

/** A transport that flips the last signature byte of every story in a list. */
const tampering: FetchFunction = async (input, init) => {
  const response = await globalThis.fetch(input, init);
  const list: { stories: { story: string }[] } = await response.json();
  for (const entry of list.stories) {
    const bytes = fromBase64(entry.story);
    bytes[bytes.length - 1] = (bytes[bytes.length - 1] ?? 0) ^ 1;
    entry.story = toBase64Url(bytes);
  }
  const headers = new Headers(response.headers);
  headers.delete("content-length");
  return new Response(JSON.stringify(list), { status: response.status, headers });
};

test("a text story is published, read back verified, not when tampered with, and gone once deleted", async () => {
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
  expect(read.stories).toHaveLength(1);
  const [shown] = read.stories;
  expect(shown).toMatchObject({
    storyIdText: story.storyIdText,
    accountText: account,
    text: "Off to the lake.",
    language: "en",
    paidPartnership: false,
  });
  expect(shown && shown.expiresAt - shown.publishedAt).toBe(86_400);

  const tampered = await readAccountStories({
    client: createApiClient({ baseUrl: hub.url, fetch: tampering }),
    viewer,
    account,
  });
  expect(tampered).toEqual({ ok: true, stories: [], failed: 1 });

  expect(await deleteStory({ client, storyId: story.storyIdText })).toEqual({ ok: true });
  expect(await readAccountStories({ client: reader, viewer, account })).toEqual({
    ok: true,
    stories: [],
    failed: 0,
  });
});
