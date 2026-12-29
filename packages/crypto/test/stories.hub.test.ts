// Stories against the real hub: a text story published, read back verified
// by a viewer, refused when the answer was tampered with, shown once when
// served twice, left out once it ended by the viewer's clock, and gone
// once deleted; a mention read back until the mentioned person took it out; an
// image story published once though its answers were lost, read back and
// downloaded; one held past the window signed anew; the stories that one device signed; a video story read back
// with what a player may load, and withheld without it; and the story row,
// which names a followed account with a live story and not one without.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  createAccount,
  deleteStory,
  directoryAddresses,
  downloadImage,
  endStoryMention,
  fromBase64,
  type ImageStoryOptions,
  loadCrypto,
  MemorySecretStore,
  publishImageStory,
  publishStory,
  readAccountStories,
  readDeviceStories,
  readFollowedStories,
  readPlayback,
  readProjectStories,
  StaffClient,
  systemClock,
  toBase64Url,
  toHex,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { withSecondDevice } from "./accounts.ts";
import { filmStory, imageAuthor } from "./author.ts";
import { startHub, stopAllHubs, type TestHub, withHandlers } from "./hub.ts";
import { png } from "./png.ts";

let crypto: WhitespaceCrypto;

beforeAll(async () => {
  crypto = await loadCrypto();
});

afterAll(async () => {
  await stopAllHubs();
});

interface Listed {
  stories: { story: string; story_id: string; derivations?: { derivation: string }[] }[];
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
  expect(tampered).toEqual({ ok: true, stories: [], failed: 1, delisted: 0, unsupported: [] });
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
    unsupported: [],
  });

  expect(await deleteStory({ client, storyId: story.storyIdText })).toEqual({ ok: true });
  expect(await readAccountStories({ client: reader, viewer, account })).toEqual({
    ok: true,
    stories: [],
    failed: 0,
    delisted: 0,
    unsupported: [],
  });
});

test("a viewer reads whom a story mentions until that person takes their name out", async () => {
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
  const [author, mentioned] = [await account(), await account()];
  const story = author.session.signStory("At the lake together.", {
    language: "en",
    mention: mentioned.session.accountText,
    createdAt: systemClock(),
  });
  expect(await publishStory({ client: author.client, story })).toEqual({ ok: true });
  const read = async () => {
    const list = await readAccountStories({
      client: createApiClient({ baseUrl: hub.url }),
      viewer: crypto.createViewerState(hub.rootKey),
      account: author.session.accountText,
    });
    if (!list.ok) throw new Error(list.error.message);
    return list.stories.map(({ story }) => [story.mentioned, story.hasMention]);
  };
  expect(await read()).toEqual([[mentioned.session.accountText, true]]);
  const out = { client: mentioned.client, storyId: story.storyIdText };
  expect(await endStoryMention(out)).toEqual({ ok: true });
  expect(await read()).toEqual([[null, true]]);
});

test("the stories in a project are checked each against its own author, and the members alone read those for them", async () => {
  // It opens the projects too: without them no story names one.
  const hub = await startHub({ env: { WS_TEST_HUB_PAID_WORK: "yes" } });
  // What happens to a list of the project on its way to a member.
  let edit = (_: Listed) => {};
  const through: FetchFunction = (input, init) =>
    input.includes("/by-project/")
      ? editing((list) => edit(list))(input, init)
      : fetch(input, init);
  const account = async () => {
    const created = await createAccount(crypto, {
      baseUrl: hub.url,
      hubRootKey: hub.rootKey,
      store: new MemorySecretStore(),
      allowCleartextSigning: true,
      fetch: through,
    });
    if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
    return created;
  };
  const answered = <T>(answer: { ok: true; data: T } | { ok: false; error: Error }): T => {
    if (!answer.ok) throw answer.error;
    return answer.data;
  };
  const [ada, ben] = [await account(), await account()];
  const named = { name: "Night Atlas", creation_key: "01".repeat(16) };
  const { id: project } = answered(await ada.client.post("/projects", { body: named }));
  const { id: invitation_id } = answered(
    await ada.client.post("/projects/{id}/invitations", {
      path: { id: project },
      body: { account: ben.session.accountText, role: "contributor" },
    }),
  );
  const accept = "/projects/{id}/invitations/{invitation_id}/accept";
  answered(await ben.client.post(accept, { path: { id: project, invitation_id } }));
  const ids: string[] = [];
  for (const [by, text] of [
    [ada, "By the owner."],
    [ben, "By a member."],
  ] as const) {
    const story = by.session.signStory(text, { language: "en", createdAt: systemClock() });
    const place = { project, membersOnly: true };
    expect(await publishStory({ client: by.client, story, ...place })).toEqual({ ok: true });
    ids.push(story.storyIdText);
  }

  const read = async (client = ben.client, member = true) => {
    const viewer = crypto.createViewerState(hub.rootKey);
    const list = await readProjectStories({ client, viewer, project, member });
    if (!list.ok) throw list.error;
    const texts = list.stories.map(({ story: { accountText, content } }) => [
      accountText,
      content.kind === "text" && content.text,
    ]);
    const off = list.stories.filter(({ takenOff }) => takenOff).length;
    return [new Map(texts.map(([by, text]) => [by, text])), list.failed, off];
  };
  const both = [
    [ada.session.accountText, "By the owner."],
    [ben.session.accountText, "By a member."],
  ] as const;
  expect(await read()).toEqual([new Map(both), 0, 0]);
  expect(await read(createApiClient({ baseUrl: hub.url }), false)).toEqual([new Map(), 0, 0]);

  // What the hub serves of one author cannot spoil or stand for another's.
  edit = ({ stories }) => tamper({ stories: stories.filter((one) => one.story_id === ids[0]) });
  expect(await read()).toEqual([new Map(both.slice(1)), 1, 0]);
  edit = () => {};

  const off = { path: { story_id: ids[1] ?? "", project } };
  answered(await ada.client.delete("/stories/{story_id}/pages/{project}", off));
  // Its author alone still reads it, marked.
  expect(await read()).toEqual([new Map(both), 0, 1]);
  expect(await read(ada.client)).toEqual([new Map(both.slice(0, 1)), 0, 0]);
});

/** A 9:16 image, a new account on `hub`, and a publication of it that counts its requests. */
async function imageStory(hub: TestHub, seed: number) {
  const created = await createAccount(crypto, {
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  const { session } = created;
  const bytes = png(9, 16, seed);
  /** `METHOD path` of every request to the hub and the provider, ids left out. */
  const sent: string[] = [];
  /** Lets the hub answer the first request of this name, then drops the answer. */
  const lose = new Set<string>();
  const fetch: FetchFunction = async (input, init) => {
    const { pathname } = new URL(String(input));
    const name = `${init?.method ?? "GET"} ${pathname.replace(/[0-9a-f]{66}/, "{id}")}`;
    sent.push(name);
    const response = await globalThis.fetch(input, init);
    if (!lose.delete(name)) return response;
    await response.arrayBuffer();
    throw new TypeError("the connection broke");
  };
  const publish = (over: Partial<ImageStoryOptions> = {}) =>
    publishImageStory({
      crypto,
      session,
      client: createApiClient({
        baseUrl: hub.url,
        allowCleartextSigning: true,
        signer: session.signer(),
        fetch,
      }),
      fetch,
      clock: systemClock,
      image: {
        contentId: crypto.contentId(bytes),
        size: bytes.length,
        mediaType: "image/png",
        width: 9,
        height: 16,
        aspectRatio: 4,
        altText: "Nine by sixteen.",
      },
      bytes: async () => bytes,
      ...over,
    });
  const reader = createApiClient({ baseUrl: hub.url });
  const viewer = crypto.createViewerState(hub.rootKey);
  const read = async () => {
    const list = await readAccountStories({ client: reader, viewer, account: session.accountText });
    if (!list.ok) throw new Error(list.error.message);
    expect([list.failed, list.delisted]).toEqual([0, 0]);
    return list.stories.map(({ story }) => story);
  };
  return { bytes, sent, lose, publish, read, addresses: directoryAddresses(reader, viewer) };
}

const UPLOAD = "POST /hosted-storage/v1/uploads";
const REGISTER = "PUT /media/manifests/{id}";
const PUBLISH = "PUT /stories/{id}";

test("the stories of one device are those that it signed, wherever they show", async () => {
  const hub = await startHub({ env: { WS_TEST_HUB_PAID_WORK: "yes" } });
  const { first, second, viewer } = await withSecondDevice(crypto, hub);
  const body = { name: "Night Atlas", creation_key: "01".repeat(16) };
  const made = await first.client.post("/projects", { body });
  if (!made.ok) throw made.error;
  const tell = async ({ client, session }: typeof first, text: string, project?: string) => {
    const story = session.signStory(text, { language: "en", createdAt: systemClock() });
    const place = project === undefined ? {} : { project, membersOnly: true };
    expect(await publishStory({ client, story, ...place })).toEqual({ ok: true });
  };
  await tell(first, "By the first.");
  await tell(second, "By the second.");
  await tell(second, "In a project.", made.data.id);
  const list = await readDeviceStories({
    crypto,
    client: first.client,
    viewer,
    account: first.session.accountText,
    device: toHex(second.session.deviceKeyId),
  });
  if (!list.ok) throw list.error;
  const texts = list.stories.map(({ story: { content }, project }) => [
    content.kind === "text" && content.text,
    project,
  ]);
  expect(new Map(texts as [string, string | null][])).toEqual(
    new Map([
      ["By the second.", null],
      ["In a project.", made.data.id],
    ]),
  );
  expect(list.failed).toBe(0);
});

test("an image story is published once though each answer was lost, read back and downloaded", async () => {
  const { bytes, sent, lose, publish, read, addresses } = await imageStory(
    await startHub(withHandlers),
    1,
  );
  for (const name of [UPLOAD, REGISTER, PUBLISH]) lose.add(name);
  // The provider is asked after the lost upload, so the first call goes on.
  const first = await publish();
  if (first.kind !== "retry") throw new Error(first.kind);
  const second = await publish({ resumable: first.resumable });
  if (second.kind !== "retry") throw new Error(second.kind);
  expect(second.resumable.story).not.toBeNull();
  const third = await publish({ resumable: second.resumable });
  if (third.kind !== "published") throw new Error(third.kind);
  expect(third.storyId).toBe(second.resumable.story?.signed.storyIdText);
  expect(sent.filter((name) => !name.startsWith("HEAD"))).toEqual([
    "POST /media/grants",
    UPLOAD,
    REGISTER,
    REGISTER,
    PUBLISH,
    PUBLISH,
  ]);

  const [story, ...more] = await read();
  expect(more).toEqual([]);
  expect(story?.storyIdText).toBe(third.storyId);
  if (story?.content.kind !== "image") throw new Error("not an image");
  const { imageOriginal, imageSize, imageMediaType, imageLocations } = story.content;
  const downloaded = await downloadImage({
    crypto,
    image: {
      original: imageOriginal,
      size: imageSize,
      mediaType: imageMediaType,
      locations: imageLocations,
    },
    addresses,
  });
  if (!downloaded.ok) throw new Error(downloaded.reason);
  expect(Buffer.from(downloaded.bytes).equals(Buffer.from(bytes))).toBe(true);
});

test("a video story is read back with what a player may load, and withheld without it", async () => {
  const hub = await startHub(withHandlers);
  const { session, client, account } = await imageAuthor(crypto, hub, {
    handle: "lagoon",
    name: "Lagoon",
  });
  const fixture = (name: string) =>
    new Uint8Array(readFileSync(join(__dirname, "../../../crates/ws-video/tests/fixtures", name)));
  const storyId = await filmStory(
    crypto,
    { session, client },
    {
      file: fixture("portrait.mp4"),
      poster: fixture("portrait.jpg"),
      altText: "The tide comes in.",
    },
  );

  const viewer = crypto.createViewerState(hub.rootKey);
  const reader = createApiClient({ baseUrl: hub.url });
  const read = await readAccountStories({ client: reader, viewer, account });
  if (!read.ok) throw new Error(read.error.message);
  const [shown] = read.stories;
  expect(shown?.story).toMatchObject({
    storyIdText: storyId,
    content: { kind: "video", width: 180, height: 320, altText: "The tide comes in." },
  });
  expect(shown?.displayHints).toMatchObject({ width: 180, height: 320 });
  const { objects, locations } = shown?.playback ?? { objects: [], locations: [] };
  const addresses = directoryAddresses(reader, viewer);
  const playback = await readPlayback(objects, ({ contentId: original, size }) =>
    downloadImage({ crypto, image: { original, size, mediaType: null, locations }, addresses }),
  );
  expect(playback).toMatchObject({ kind: "ready", versions: [{ segments: [{ start: 0 }] }] });

  // A moderator with a case plays it at its end too, with the hub's answers of up to a day ago.
  const end = unixSeconds(systemClock() + 86_400);
  const list = await reader.get("/stories/by-account/{account}", { path: { account } });
  if (!list.ok) throw new Error(list.error.message);
  const { stories, directory } = list.data;
  const served = { ...stories[0], record: stories[0]?.publication, author: account, directory };
  const caseStory = await new StaffClient({
    baseUrl: hub.url,
    signer: crypto
      .generateStaffKey()
      .staffSigner({ hubRootKey: hub.rootKey, staffId: "5f".repeat(16) }),
    fetch: async () => Response.json({ ...served, state: "ended" }),
    allowCleartextSigning: true,
  }).caseStory({
    caseId: "9a".repeat(16),
    storyId,
    author: account,
    viewer: crypto.createViewerState(hub.rootKey, () => end),
    directory: reader,
  });
  if (!caseStory.ok) throw new Error(caseStory.error.message);
  expect(caseStory.story?.storyIdText).toBe(storyId);
  expect([...caseStory.recordings.values()]).toEqual([objects]);

  for (const edit of [
    (list: Listed) => {
      for (const story of list.stories) story.derivations = [];
    },
    (list: Listed) => {
      for (const one of list.stories.flatMap((story) => story.derivations ?? [])) {
        const signed = fromBase64(one.derivation);
        signed[signed.length - 1] = (signed[signed.length - 1] ?? 0) ^ 1;
        one.derivation = toBase64Url(signed);
      }
    },
  ]) {
    const through = createApiClient({ baseUrl: hub.url, fetch: editing(edit) });
    const list = await readAccountStories({ client: through, viewer, account });
    expect(list).toMatchObject({ ok: true, stories: [], failed: 1 });
  }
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
    accounts: [
      {
        account: teller.session.accountText,
        newestStoryId: story.storyIdText,
        isProject: false,
      },
    ],
  });
});
