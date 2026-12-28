// Shared drafts with files against the real hub and its hosted provider: a
// member who has read nothing else loads the photo and plays the sound, and
// the owner makes a post of the draft, which ends it. Run with `pnpm test:hub`.

import { readFileSync } from "node:fs";
import * as core from "@whitespace/crypto";
import { headerSize } from "@whitespace/crypto/image-header";
import { soundOf } from "@whitespace/crypto/test-author";
import { startHub, stopAllHubs, type TestHub } from "@whitespace/crypto/test-hub";
import { scene } from "@whitespace/crypto/test-png";
import { IDBFactory } from "fake-indexeddb";
import type { PostImage } from "../images/read";
import { type AccountApi, SessionController } from "../session/controller";
import { storesFor } from "../state/accountStores";
import type { RecordingWay } from "../state/images";
import { nodeFetch } from "../testing/nodeFetch";
import { nodePhotoEncoder } from "../testing/nodePhotos";

jest.mock("../members/offered", () => ({ VOICES_OFFERED: true }));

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

const globals = globalThis as { indexedDB?: unknown; fetch?: unknown; BroadcastChannel?: unknown };
const original = { ...globals };

let north: Awaited<ReturnType<typeof newOrganisation>>;

beforeAll(async () => {
  const env = { WS_TEST_HUB_VOICES: "yes", WS_TEST_HUB_PROVES_WEBSITES: "yes" };
  const hub: TestHub = await startHub({ env });
  mockSettings = { url: hub.url, rootKey: Buffer.from(hub.rootKey).toString("base64url") };
  globals.fetch = nodeFetch;
  globals.BroadcastChannel = undefined;
  north = await newOrganisation();
});

afterAll(async () => {
  Object.assign(globals, original);
  await stopAllHubs();
});

const SOUND = readFileSync(`${__dirname}/../../../../crates/ws-video/tests/fixtures/sound.m4a`);

/** A new account in a browser profile of its own, whose picker answers one photo. */
async function newAccount(): Promise<AccountApi> {
  globals.indexedDB = new IDBFactory();
  const env = defaultEnvironment();
  if (env.kind !== "available") throw new Error(`the environment is ${env.reason}`);
  const session = new SessionController({
    ...env,
    loadCore: async () => core,
    decodeImage: async (bytes, mediaType) => {
      const size = headerSize(bytes, mediaType);
      return size && { uri: "decoded", ...size, bytes: bytes.length, release: () => {} };
    },
    pickPhotos: async () => [{ name: "ridge.png", blob: new Blob([scene(300, 400, 1)]) }],
    encodePhoto: nodePhotoEncoder([]),
    recordings: (crypto) => ({
      stories: false,
      pick: async () => ({ name: "sound.m4a", blob: new Blob([SOUND]) }),
      copy: async () => {
        const { bytes, block } = soundOf(crypto, new Uint8Array(SOUND));
        const { size, durationMillis } = block.sound;
        const file = { contentId: crypto.contentIdText(bytes), blob: new Blob([bytes]) };
        return {
          ...{ ...file, size, durationMillis, picture: null, hiddenStart: false },
          ...{ uri: "copy", release: () => {} },
        };
      },
      poster: async () => null,
    }),
  });
  await session.start();
  await session.create();
  const state = session.getState();
  if (state.status !== "signed_in") throw new Error(state.status);
  return state.api;
}

function done<T>(answer: { ok: true; value: T } | { ok: false; problem: unknown }): T {
  if (!answer.ok) throw new Error(JSON.stringify(answer.problem));
  return answer.value;
}

/** What the store of `api` shows for `image` once its download settled. */
const settled = (api: AccountApi, image: PostImage) =>
  new Promise<string>((resolve) => {
    const { images } = storesFor(api);
    const check = () => {
      const { kind } = images.stateOf(image);
      if (kind === "shown" || kind === "failed") resolve(kind);
    };
    images.subscribe(check);
    images.want(image);
    check();
  });

/** A player that asks no provider for leave. */
const WAY: RecordingWay = {
  gate: async () => () => {},
  isRelayed: () => false,
  notRelayed: () => {},
  relayIsOff: () => {},
};

/** An organisation with its owner and a member. */
async function newOrganisation() {
  const [owner, member] = [await newAccount(), await newAccount()];
  const { organisations, voice } = owner;
  const words = { name: "North", description: "" };
  const { id } = done(await organisations.create({ ...words, creationKey: "0".repeat(32) }));
  const notice = { entity: "North", address: "1 Hill Road", contact: "mail@north.example" };
  done(await organisations.setLegalNotice(id, notice));
  done(await organisations.setWebsite(id, "https://north.example"));
  done(await organisations.checkWebsite(id));
  expect(done(await voice.setUp(id))).toBe("done");
  done(await organisations.invite(id, member.account, "member"));
  const [invitation] = done(await member.organisations.readReceivedInvitations(null)).items;
  done(await member.organisations.acceptInvitation(id, invitation?.id ?? ""));
  return { id, owner, member };
}

it("shows a member the photo of a draft, and the post that is made of it", async () => {
  const { id, owner, member } = north;
  const form = storesFor(owner).partDrafts.of("draft", { sharedBy: id });
  if (owner.photos === undefined) throw new Error("no photo kit");
  await form.addPhotos(await owner.photos.pick());
  form.setAltText("photo-1", "Green hills.");
  form.setText("The hils.");
  expect(await form.save("en")).toBe(true);

  const [entry] = done(await member.sharedDrafts.list(id));
  expect(entry).toMatchObject({
    id: form.shared.id,
    photos: 1,
    savedBy: owner.account,
  });
  const draft = done(await member.sharedDrafts.read(id, form.shared.id));
  const image = draft.shows.parts.flatMap((part) => (part.kind === "image" ? part.image : []))[0];
  if (image === undefined) throw new Error("the draft has no photo");
  expect(await settled(member, image)).toBe("shown");

  // Another text over the same photos, first as a draft and then as the post.
  form.setText("The hills.");
  expect(await form.save("en")).toBe(true);
  form.speaksAs({ id, name: "North", language: "en", manages: true });
  expect(await form.publish("en")).toBe(true);
  expect(done(await member.sharedDrafts.list(id))).toEqual([]);
  const [post] = done(await member.readPostsOf(id, null)).posts;
  expect(post).toMatchObject({
    parts: [{ kind: "image", image: { altText: "Green hills." } }, { text: "The hills." }],
  });
});

it("plays a member the sound of a draft, which an editor posts from another device", async () => {
  const { id, owner, member } = north;
  const { partDrafts, loadPicture } = storesFor(owner);
  const form = partDrafts.of("sound", { sharedBy: id });
  await form.addRecording({ name: "sound.m4a", blob: new Blob([SOUND]) });
  form.setWords("Bells");
  form.setRights(true);
  expect(await form.save("en")).toBe(true);

  expect(done(await member.sharedDrafts.list(id))[0]).toMatchObject({ recording: "sound" });
  const draft = done(await member.sharedDrafts.read(id, form.shared.id));
  const play = async (from: typeof draft.shows) => {
    const [part] = from.parts;
    if (part?.kind !== "recording" || typeof part.recording.open !== "object") return part;
    if (!("read" in part.recording.open)) return part;
    return part.recording.open.read(new AbortController().signal, WAY);
  };
  expect(await play(draft.shows)).toMatchObject({ kind: "ready" });

  // The form of somebody who has the draft from the hub alone, and not the file.
  const other = partDrafts.of("other", { sharedBy: id });
  await other.take(done(await owner.sharedDrafts.read(id, form.shared.id)), loadPicture);
  other.setText("At noon.");
  expect(await other.save("en")).toBe(true);
  other.speaksAs({ id, name: "North", language: "en", manages: true });
  expect(await other.publish("en")).toBe(false);
  other.setRights(true);
  expect(await other.publish("en")).toBe(true);
  const [post] = done(await member.readPostsOf(id, null)).posts;
  expect(post).toMatchObject({
    parts: [{ kind: "recording", recording: { title: "Bells" } }, { text: "At noon." }],
  });
});
