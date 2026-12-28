// The root keys of organisations that the app keeps, against the real hub:
// what a follower and a member see once an organisation replaced one it lost.
// Run with `pnpm test:hub`.

import { createApiClient } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import { imageAuthor } from "@whitespace/crypto/test-author";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { IDBFactory } from "fake-indexeddb";
import { SessionController } from "../session/controller";
import { nodeFetch } from "../testing/nodeFetch";

jest.mock("../members/offered", () => ({ PLACES_OFFERED: true, VOICES_OFFERED: true }));

// This project runs with the native preset, which would pick
// environment.native.ts. The web build's file is named in full.
const { defaultEnvironment } = jest.requireActual<typeof import("../session/environment")>(
  "../session/environment.ts",
);

let mockSettings: { url?: string; rootKey?: string } = {};
jest.mock("../session/config", () => ({
  ...jest.requireActual("../session/config"),
  buildHubSettings: () => mockSettings,
}));

let hub: TestHub;
/** What the hub answers in the place of the truth, by path. */
const lies = new Map<string, object>();
afterEach(() => lies.clear());

const globals = globalThis as { indexedDB?: unknown; fetch?: unknown; BroadcastChannel?: unknown };
const original = { ...globals };

beforeAll(async () => {
  hub = await startHub({ env: { WS_TEST_HUB_VOICES: "yes", WS_TEST_HUB_PROVES_WEBSITES: "yes" } });
  mockSettings = { url: hub.url, rootKey: Buffer.from(hub.rootKey).toString("base64url") };
  globals.fetch = ((input, init) => {
    const lie = lies.get(new URL(String(input)).pathname);
    const headers = { "Content-Type": "application/json" };
    return lie === undefined
      ? nodeFetch(String(input), init ?? {})
      : Promise.resolve(new Response(JSON.stringify(lie), { headers }));
  }) satisfies typeof fetch;
  globals.BroadcastChannel = undefined;
});

afterAll(async () => {
  Object.assign(globals, original);
  await stopAllHubs();
});

function done<T>(answer: { ok: true; data: T } | { ok: false; error: Error }): T {
  if (!answer.ok) throw answer.error;
  return answer.data;
}

const hubDate = async () => (await fetch(`${hub.url}/directory/hub-keys`)).headers.get("date");

/** An organisation with a public page, the keys of its owner, and with `setUp` one post. */
async function organisation(crypto: core.WhitespaceCrypto, handle: string, setUp = true) {
  const owner = await imageAuthor(crypto, hub, { handle, name: "Owner" });
  const { client, session } = owner;
  const creation = { creation_key: "0".repeat(32), name: "North" };
  const { id } = done(await client.post("/organisations", { body: creation }));
  const path = { id };
  const legal_notice = { entity: "North", address: "1 Hill Road", contact: "mail@north.example" };
  done(await client.put("/organisations/{id}/legal-notice", { path, body: legal_notice }));
  const body = { website: `https://${handle}.example` };
  done(await client.put("/organisations/{id}/website", { path, body }));
  const keys = new core.OrganisationKeys({
    crypto,
    store: new core.MemorySecretStore(),
    clientOf: (by) =>
      createApiClient({ baseUrl: hub.url, allowCleartextSigning: true, signer: by.signer() }),
    session,
    hubRootKey: hub.rootKey,
    viewer: async () => crypto.createViewerState(hub.rootKey),
  });
  const post = async (text: string) => {
    const blocks = [{ kind: "text", text }] as const;
    const draft = core.preparePost(crypto, { organisation: id, blocks, language: "en" });
    if (!draft.ok) throw new Error(draft.fault.code);
    const pending = new core.MemoryPendingStore();
    const published = await core.publishPost({
      crypto,
      session,
      client,
      voice: (of) => keys.voice(of),
      clock: core.systemClock,
      pending: pending.put(draft.pending),
      bytes: async () => new Uint8Array(),
      save: (next) => pending.save(next),
    });
    expect(published).toMatchObject({ kind: "published" });
  };
  if (setUp) {
    expect(await keys.setUp(id)).toBe("done");
    await post("North opens.");
  }
  const story = async (text: string) => {
    const voice = await keys.voice(id);
    if (voice === null) throw new Error("no voice");
    const { createdAt } = voice;
    const signed = voice.session.signStory(text, { language: "en", createdAt });
    voice.session.dispose();
    const sent = await core.publishStory({ client, story: signed, organisation: id });
    expect(sent).toEqual({ ok: true });
  };
  /** Replaces the root key, as somebody who lost the old one. */
  const replaces = async () => keys.changeRootKey(id, "lost", await keys.nextCode(id));
  return { id, client, session, keys, post, story, replaces };
}

/** A browser profile, in which the app can start again and again. */
async function browser() {
  globals.indexedDB = new IDBFactory();
  const env = defaultEnvironment();
  if (env.kind !== "available") throw new Error(`the environment is ${env.reason}`);
  const start = async (loaded: Partial<typeof core> = {}) => {
    const session = new SessionController({
      ...env,
      loadCore: async () => ({ ...core, ...loaded }),
    });
    await session.start();
    if (session.getState().status === "none") await session.create();
    const state = session.getState();
    if (state.status !== "signed_in") throw new Error(state.status);
    return state.api;
  };
  /** What the device keeps of organisations, by their ids. */
  const kept = async () => {
    const bytes = await env.store.get("organisation-keys");
    return bytes === null ? {} : JSON.parse(new TextDecoder().decode(bytes)).organisations;
  };
  return { start, kept, store: env.store };
}

it("shows a follower no post under a root key that nobody asked them about", async () => {
  const crypto = await core.loadCrypto();
  const north = await organisation(crypto, "north");
  const { start, kept, store } = await browser();
  /** The newest post: the hub leaves out one that came in the second in which its key ended. */
  const newest = async (api: Awaited<ReturnType<typeof start>>) => {
    const page = await api.readPostsOf(north.id, null);
    return page.ok ? page.value.posts[0]?.kind : page.problem;
  };
  // As a second tab, which hears nothing of the follow.
  const tab = await start();
  expect(await tab.readFeed(null)).toMatchObject({ ok: true, value: { posts: [] } });
  let api = await start();
  expect(await api.setFollow(north.id, true, "organisation")).toMatchObject({ ok: true });
  expect(await newest(api)).toBe("text");
  // A browser can drop what it stores, and a follow can come from another device.
  await store.delete("organisation-keys");
  api = await start();
  await api.voice.receiveAll();
  expect(await kept()).toMatchObject({ [north.id]: { keptFor: ["follow"] } });

  expect(await north.replaces()).toBe("done");
  expect(await newest(await start())).toBe("text");
  expect(await north.keys.replace(north.id)).toBe("done");
  await north.post("North is back.");
  api = await start();
  expect(await newest(api)).toBe("unverified");
  expect(await kept()).toMatchObject({ [north.id]: { asked: { declined: false } } });
  expect(await newest(tab)).toBe("unverified");
  // A device that cannot read what it keeps does not take that for nothing.
  const get = store.get.bind(store);
  const broken = jest.spyOn(store, "get").mockImplementation((name) => {
    if (name === "organisation-keys") throw new Error("broken");
    return get(name);
  });
  expect(await newest(tab)).toBe("unverified");
  broken.mockRestore();

  // Without the follow nothing stays, so who follows again has nothing to compare.
  expect(await api.setFollow(north.id, false)).toMatchObject({ ok: true });
  expect(await kept()).toEqual({});
  expect(await newest(api)).toBe("text");

  // Whoever knows no root key of it believes the hub, but only of an organisation.
  api = await start();
  lies.set(`/organisations/${north.id}/page`, {});
  expect(await newest(api)).toBe("unverified");
  lies.clear();
  expect(await newest(api)).toBe("text");
  expect(await api.setFollow(north.id, true, "organisation")).toMatchObject({ ok: true });
  expect(await newest(api)).toBe("text");

  // A member's device keeps it as well, until they leave.
  expect(await api.setFollow(north.id, false)).toMatchObject({ ok: true });
  const invited = done(
    await north.client.post("/organisations/{id}/invitations", {
      path: { id: north.id },
      body: { account: api.account, role: "member" },
    }),
  );
  await api.organisations.acceptInvitation(north.id, invited.id);
  await api.voice.receiveAll();
  expect(await kept()).toMatchObject({ [north.id]: { keptFor: ["member"] } });
  expect(await api.organisations.leave(north.id)).toMatchObject({ ok: true });
  expect(await kept()).toEqual({});
});

it("reads on under the root key a follow kept, also when nothing else was read", async () => {
  const early = await organisation(await core.loadCrypto(), "early");
  expect(await early.replaces()).toBe("done");
  expect(await early.keys.replace(early.id)).toBe("done");
  await early.post("Early is back.");
  const { start } = await browser();
  const api = await start();
  // An empty page brings the reading state no key of the hub.
  expect(await api.readFeed(null)).toMatchObject({ ok: true, value: { posts: [] } });
  expect(await api.setFollow(early.id, true, "organisation")).toMatchObject({ ok: true });
  const page = await api.readPostsOf(early.id, null);
  expect(page.ok && page.value.posts[0]?.kind).toBe("text");

  // The follow can keep it just after another read found no root key.
  await early.story("Early tells.");
  for (const what of ["checkWithPins", "readAccountStories"] as const) {
    let follow = async () => {};
    const held = async (...given: unknown[]) => {
      const answer = await (core[what] as (...given: unknown[]) => Promise<unknown>)(...given);
      await follow();
      return answer;
    };
    const slow = await (await browser()).start({ [what]: held });
    follow = async () => {
      follow = async () => {};
      const followed = await slow.setFollow(early.id, true, "organisation");
      expect(followed).toMatchObject({ ok: true });
    };
    if (what === "checkWithPins") {
      const read = await slow.readPostsOf(early.id, null);
      expect(read.ok && read.value.posts[0]?.kind).toBe("text");
    } else {
      const told = await slow.readStories(early.id, new AbortController().signal);
      expect(told).toMatchObject({ ok: true, value: { failed: false } });
    }
  }
}, 60_000);

it("asks about each organisation in a list, whatever the directory shows of another", async () => {
  const crypto = await core.loadCrypto();
  const asks = await organisation(crypto, "asks");
  const broken = await organisation(crypto, "broken");
  const { start, kept } = await browser();
  const api = await start();
  for (const { id, replaces, keys, post } of [asks, broken]) {
    expect(await api.setFollow(id, true, "organisation")).toMatchObject({ ok: true });
    expect(await replaces()).toBe("done");
    expect(await keys.replace(id)).toBe("done");
    await post("Back again.");
  }
  // The answer about one is that of the other, so nothing follows from its root key.
  const of = (id: string) => `/directory/accounts/${id}/root-key`;
  lies.set(of(broken.id), await (await fetch(`${hub.url}${of(asks.id)}`)).json());
  const page = await api.readFeed(null);
  expect(page.ok && page.value.posts[0]?.kind).toBe("unverified");
  expect(await kept()).toMatchObject({ [asks.id]: { asked: { declined: false } } });
  expect(await api.voice.readOpenQuestions()).toEqual({ ok: true, value: [asks.id] });
}, 60_000);

it("reads a draft of an organisation under the root key that its posts have", async () => {
  const works = await organisation(await core.loadCrypto(), "works");
  const { start, kept } = await browser();
  const api = await start();
  expect(await api.setFollow(works.id, true, "organisation")).toMatchObject({ ok: true });
  expect(await works.replaces()).toBe("done");
  expect(await works.keys.replace(works.id)).toBe("done");
  await works.post("The draft.");
  // A post says nothing of being a draft, so one stands for the other here.
  const path = { account: works.id };
  const { posts, directory } = done(
    await works.client.get("/posts/by-account/{account}", { path }),
  );
  const [view] = posts;
  if (view === undefined) throw new Error("no post");
  const request = "0".repeat(32);
  lies.set(`/collaborations/requests/${request}/drafts/${view.post_id}`, {
    ...{ post: view.post, delisted: [], derivations: [], directory },
    submitted_at: Date.parse((await hubDate()) ?? "") / 1000,
  });
  const of = { request, draft: view.post_id, author: works.id };
  const stranger = await (await browser()).start();
  expect(await stranger.collaborations.of(null).readDraft(of)).toMatchObject({
    ok: true,
    value: { kind: "text" },
  });
  // Who keeps the old one is asked first.
  const read = await api.collaborations.of(null).readDraft(of);
  expect(read).toMatchObject({ ok: true, value: { kind: "unverified" } });
  expect(await kept()).toMatchObject({ [works.id]: { asked: { declined: false } } });
}, 60_000);

let over = false;
beforeEach(() => {
  over = false;
});
afterEach(() => {
  over = true;
});

it("reads on in the session in which an owner replaced the root key", async () => {
  const mine = await organisation(await core.loadCrypto(), "mine");
  const { start } = await browser();
  const api = await start();
  const invited = done(
    await mine.client.post("/organisations/{id}/invitations", {
      path: { id: mine.id },
      body: { account: api.account, role: "owner" },
    }),
  );
  await api.organisations.acceptInvitation(mine.id, invited.id);
  await api.voice.receiveAll();
  const newest = async () => {
    const page = await api.readPostsOf(mine.id, null);
    return page.ok ? page.value.posts[0]?.kind : page.problem;
  };
  expect(await newest()).toBe("text");
  // The hub leaves out a post that came in the second in which its key ended.
  const posted = await hubDate();
  while (!over && (await hubDate()) === posted) {
    // Lets the test's time limit have its turn.
    await new Promise((next) => setTimeout(next));
  }
  const next = await api.voice.readNextCode(mine.id);
  if (!next.ok) throw new Error("no main key");
  expect(await api.voice.changeMainKey(mine.id, "lost", next.value)).toEqual({
    ok: true,
    value: "done",
  });
  // Now only the new root key vouches for the posts.
  expect(await api.voice.replace(mine.id)).toEqual({ ok: true, value: "done" });
  expect(await newest()).toBe("text");
}, 60_000);

it("asks about a replaced root key once the person opens the page", async () => {
  const east = await organisation(await core.loadCrypto(), "east");
  const stranger = await (await browser()).start();
  const seen = async (by: typeof stranger) => {
    const posts = await by.readPostsOf(east.id, null);
    return posts.ok ? posts.value.posts[0]?.kind : posts.problem;
  };
  expect(await seen(stranger)).toBe("text");
  const { start } = await browser();
  const api = await start();
  expect(await api.setFollow(east.id, true, "organisation")).toMatchObject({ ok: true });
  expect(await east.replaces()).toBe("done");
  const read = async () => {
    const replaced = await api.voice.readReplaced(east.id);
    if (!replaced.ok) throw new Error(replaced.problem.kind);
    return replaced.value;
  };
  const { asked, last } = await read();
  const code = asked?.code ?? "";
  expect(last).toEqual({ code, at: asked?.replacedAt });
  expect(await api.voice.readOpenQuestions()).toEqual({ ok: true, value: [east.id] });

  // The answer holds in the running session.
  expect(await east.keys.replace(east.id)).toBe("done");
  await east.post("East is back.");
  // Nor does a session go by it that knew the old one from reading alone.
  expect(await seen(stranger)).toBe("unverified");
  expect(await seen(api)).toBe("unverified");
  expect(await api.voice.agree(east.id, code)).toEqual({ ok: true, value: true });
  expect(await seen(api)).toBe("text");
  expect(await read()).toEqual({ asked: null, last });
  expect(await api.voice.readOpenQuestions()).toEqual({ ok: true, value: [] });
}, 60_000);

it("asks about a replaced root key once a story needs it", async () => {
  const south = await organisation(await core.loadCrypto(), "south");
  const { start, kept } = await browser();
  const api = await start();
  expect(await api.setFollow(south.id, true, "organisation")).toMatchObject({ ok: true });
  expect(await south.replaces()).toBe("done");
  expect(await south.keys.replace(south.id)).toBe("done");
  await south.story("South tells.");
  const { signal } = new AbortController();
  expect(await api.readStories(south.id, signal)).toMatchObject({
    ok: true,
    value: { failed: true },
  });
  expect(await kept()).toMatchObject({ [south.id]: { asked: { declined: false } } });

  const stranger = await (await browser()).start();
  const told = await stranger.readStories(south.id, signal);
  expect(told).toMatchObject({
    ok: true,
    value: { failed: false, stories: [{ account: south.id }] },
  });
}, 60_000);

it("keeps no root key of a person or of itself on the word of the hub, and reads on", async () => {
  const west = await organisation(await core.loadCrypto(), "west");
  const { start, kept, store } = await browser();
  const api = await start();
  const person = west.session.accountText;
  const listed = [person, api.account].map((account) => ({ account, kind: "organisation" }));
  lies.set("/social/following", { accounts: listed, next_cursor: null });
  expect(await api.setFollow(person, true)).toMatchObject({ ok: true });
  expect(await kept()).toEqual({});
  await api.voice.receiveAll();
  // Known limit: for a follow that this device did not see, the hub names the kind.
  expect(Object.keys(await kept())).toEqual([person]);

  const read = async () => {
    const page = await (await start()).readPostsOf(west.id, null);
    return page.ok ? page.value.posts.map(({ kind }) => kind) : page.problem;
  };
  const write = (text: string) => store.set("organisation-keys", new TextEncoder().encode(text));
  const bytes = await store.get("organisation-keys");
  const { device, organisations } = JSON.parse(new TextDecoder().decode(bytes ?? undefined));
  await write(JSON.stringify({ device, organisations: { [api.account]: organisations[person] } }));
  expect(await read()).toEqual(["text"]);
  await write("{");
  expect(await read()).toEqual(["text"]);
});

it("keeps the root key of a followed organisation once it has one, until the organisation ends", async () => {
  const late = await organisation(await core.loadCrypto(), "late", false);
  const { start, kept } = await browser();
  const api = await start();
  expect(await api.setFollow(late.id, true, "organisation")).toMatchObject({ ok: true });
  await api.voice.receiveAll();
  expect(await kept()).toMatchObject({ [late.id]: { rootKey: null } });
  expect(await late.keys.setUp(late.id)).toBe("done");
  await api.voice.receiveAll();
  expect(await kept()).toMatchObject({ [late.id]: { rootKey: expect.any(String) } });
  expect(await api.setFollow(late.id, false)).toMatchObject({ ok: true });

  const own = await api.organisations.create({
    creationKey: "1".repeat(32),
    name: "Own",
    description: "",
  });
  if (!own.ok) throw new Error("no organisation");
  const notice = { entity: "Own", address: "1 Hill Road", contact: "mail@own.example" };
  await api.organisations.setLegalNotice(own.value.id, notice);
  await api.organisations.setWebsite(own.value.id, "https://own.example");
  await api.voice.receiveAll();
  expect(await api.setFollow(own.value.id, true, "organisation")).toMatchObject({ ok: true });
  expect(await kept()).toMatchObject({ [own.value.id]: { keptFor: ["member", "follow"] } });
  // Its owner changes the root key, and reads who did it.
  expect(await api.voice.setUp(own.value.id)).toEqual({ ok: true, value: "done" });
  for (const how of ["planned", "lost"] as const) {
    const next = await api.voice.readNextCode(own.value.id);
    if (!next.ok) throw new Error("no main key");
    const changed = await api.voice.changeMainKey(own.value.id, how, next.value);
    expect(changed).toEqual({ ok: true, value: "done" });
  }
  const by = api.account;
  const at = expect.any(Number);
  expect(await api.voice.readMainKeyChanges(own.value.id)).toEqual({
    ok: true,
    value: [
      { at, by, replacement: true },
      { at, by, replacement: false },
    ],
  });
  expect(await api.organisations.delete(own.value.id)).toMatchObject({ ok: true });
  expect(await kept()).toEqual({});
});
