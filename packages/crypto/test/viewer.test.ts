// The viewer state against the fixture that crates/ws-ffi/tests/viewer.rs
// builds from test seeds and checks against its own expectations.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { createApiClient } from "@whitespace/api-client";
import { pinServedRootKey } from "../src/directory.ts";
import {
  type Clock,
  CryptoError,
  fromHex,
  loadCrypto,
  MemorySecretStore,
  maxUnixSeconds,
  type RootKey,
  readPost,
  StaffClient,
  signInWithPhrase,
  toBase64Url,
  toHex,
  type UnixSeconds,
  unixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { changeToSuccessor, hexOf, loadFixture, type Published } from "./helpers.ts";

const f = loadFixture();

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

const fixed: Clock = () => f.now;

function ready(clock: Clock = fixed): ViewerState {
  const state = crypto.createViewerState(f.hubRootKey, clock);
  for (const certificate of f.hubKeyCertificates) state.addHubKeyCertificate(certificate);
  state.pinRootKey(f.account, f.rootKeyStatement, []);
  return state;
}

function verify(state: ViewerState, published: Published) {
  return state.verifyPost({
    record: published.record,
    post: published.post,
    standings: [published.standing],
    requestedPost: published.postId,
  });
}

function codeOf(run: () => unknown): string {
  try {
    run();
  } catch (error: unknown) {
    if (error instanceof CryptoError) return error.code;
    throw error;
  }
  throw new Error("expected a CryptoError");
}

test("a published post verifies", () => {
  const post = verify(ready(), f.active);
  expect(post.postIdText).toBe(f.active.postIdText);
  expect(post.accountText).toBe("ac".repeat(16));
  expect(hexOf(post.signerKeyId)).toBe(hexOf(f.active.deviceKeyId));
  expect(post.createdAt).toBe(f.now - 600);
  expect(post.receivedAt).toBe(f.now - 500);
  expect(post.publishedAt).toBe(f.now - 400);
  expect(post.language).toBe("en");
  expect(post.paidPartnership).toBe(false);
  expect(post.blocks).toEqual([
    {
      kind: "text",
      typeCode: 1,
      text: "Hello from the fixture.",
      imageOriginal: null,
      aspectRatio: null,
      altText: null,
      imageSize: null,
      imageMediaType: null,
      imageLocations: [],
      recordingOriginal: null,
      recordingSize: null,
      durationMs: null,
      width: null,
      height: null,
      title: null,
    },
  ]);
  expect(post.manifestIdText).toBeNull();
  expect(Object.isFrozen(post)).toBe(true);
});

test("an image block says what to fetch and what the bytes must be", () => {
  const manifest = f.image.manifest;
  if (manifest === undefined) throw new Error("the fixture's image post has a manifest");
  const post = ready().verifyPost({
    record: f.image.record,
    post: f.image.post,
    manifest,
    standings: [f.image.standing],
  });
  expect(post.manifestIdText).toBe(crypto.contentIdText(manifest));
  const image = post.blocks[1];
  expect(image).toEqual({
    kind: "image",
    typeCode: 2,
    text: null,
    imageOriginal: crypto.contentIdText(new TextEncoder().encode("the fixture's image")),
    aspectRatio: 1,
    altText: "A grey square.",
    imageSize: 1000,
    imageMediaType: "image/jpeg",
    imageLocations: [],
    recordingOriginal: null,
    recordingSize: null,
    durationMs: null,
    width: null,
    height: null,
    title: null,
  });
  expect(Object.isFrozen(image?.imageLocations)).toBe(true);
});

test("what does not check out is refused", () => {
  const state = ready();
  const tampered = f.active.post.slice();
  tampered[tampered.length - 1] = (tampered[tampered.length - 1] ?? 0) ^ 1;
  // The record names the post by its id, a hash of the envelope, so a
  // changed post no longer belongs to its record.
  expect(codeOf(() => verify(state, { ...f.active, post: tampered }))).toBe("publication_mismatch");
  expect(codeOf(() => verify(state, { ...f.active, record: f.revoked.record }))).toBe(
    "publication_mismatch",
  );
  expect(codeOf(() => verify(state, { ...f.active, postId: f.revoked.postId }))).toBe(
    "publication_mismatch",
  );
  expect(
    codeOf(() =>
      state.verifyPost({
        record: f.active.record,
        post: f.active.post,
        standings: [],
        requestedPost: f.active.postId,
      }),
    ),
  ).toBe("wrong_signer");
});

test("a post by a revoked key is refused and the revocation survives a restart", () => {
  const state = ready();
  expect(state.knowsRevocation(f.account, f.revoked.deviceKeyId)).toBe(false);
  expect(codeOf(() => verify(state, f.revoked))).toBe("wrong_signer");
  expect(state.knowsRevocation(f.account, f.revoked.deviceKeyId)).toBe(true);

  const restored = crypto.restoreViewerState(f.hubRootKey, state.exportForDeviceStorage(), fixed);
  expect(restored.knowsRevocation(f.account, f.revoked.deviceKeyId)).toBe(true);
  expect(verify(restored, f.active).postIdText).toBe(f.active.postIdText);
});

test("terms are shown, signed and verified from the same bytes", () => {
  const account = toHex(f.account);
  const terms = crypto.readTerms(f.terms);
  expect(terms).toEqual({
    termsIdText: crypto.contentIdText(f.terms),
    requestText: "07".repeat(16),
    number: 2,
    accounts: { first: account, second: "bd".repeat(16) },
    owner: "second",
    answerDays: 7,
    changeRounds: 2,
    publicDays: 30,
    sharesFigures: true,
    title: "The harbour",
    agreed: "",
    parts: [
      { kind: "story", by: "first", lastDay: 20_900, shows: "A walk at night.", price: 50_000 },
    ],
    payment: { payer: "second", commissionRate: 500 },
    monthly: null,
  });
  // A session signs the bytes the fixture's device signed, up to the key.
  const session = crypto.generateSession(f.account, f.hubRootKey);
  const signedAt = unixSeconds(f.now - 60);
  const mine = session.signTerms(f.terms, "first", { signedAt });
  const payload = (envelope: Uint8Array) => hexOf(envelope.subarray(38, 73 + f.terms.length));
  expect(payload(mine)).toBe(payload(f.termsSignature));
  expect(codeOf(() => session.signTerms(f.terms.subarray(1), "first", { signedAt }))).toBe(
    "unknown_version",
  );

  const state = ready();
  const given = {
    signature: f.termsSignature,
    standings: [f.active.standing],
    account: f.account,
    terms: f.terms,
    side: "first" as const,
    receivedAt: f.now,
  };
  expect(state.verifyTerms(given)).toEqual({ signedAt, forItself: true, cameBackAt: null });
  for (const [change, code] of [
    [{ side: "second" }, "terms_mismatch"],
    [{ terms: f.active.post }, "terms_mismatch"],
    [{ standings: [] }, "wrong_signer"],
  ] as const) {
    expect(codeOf(() => state.verifyTerms({ ...given, ...change }))).toBe(code);
  }
});

test("the terms of a partnership are read with their fee and their last start", () => {
  const { signatures } = JSON.parse(
    readFileSync(
      join(__dirname, "../../../crates/ws-protocol/tests/vectors/collaborations-v1.json"),
      "utf8",
    ),
  );
  const read = (name: string) => {
    const { envelope } = signatures.find((one: { name: string }) => one.name === name);
    const bytes = fromHex(envelope);
    const length = new DataView(bytes.buffer).getUint32(38);
    // Behind the fields of fixed length, before the count of extensions.
    return crypto.readTerms(bytes.subarray(42 + 30, 42 + length - 1));
  };
  expect(read("partnership")).toMatchObject({
    payment: { payer: "first", commissionRate: 500 },
    monthly: { fee: 30_000, lastStart: null },
  });
  expect(read("partnership-at-limits").monthly).toEqual({ fee: 200_000, lastStart: 21_000 });
});

test("a draft of a collaboration verifies without a record of the hub", () => {
  const state = ready();
  const { manifest } = f.image;
  if (manifest === undefined) throw new Error("the fixture has a post without its manifest");
  const given = {
    post: f.image.post,
    receivedAt: f.now,
    manifest: { envelope: manifest, receivedAt: f.now },
    standings: [f.image.standing],
    requestedPost: f.image.postId,
    account: f.account,
  };
  const { publishedAt, receivedAt, ...draft } = state.verifyDraft(given);
  expect([receivedAt, publishedAt]).toEqual([f.now, f.now]);
  const verified = state.verifyPost({ ...f.image, manifest, standings: [f.image.standing] });
  expect(verified).toMatchObject(draft);
  for (const [change, code] of [
    [{ requestedPost: f.active.postId }, "publication_mismatch"],
    [{ manifest: { envelope: f.image.post, receivedAt: f.now } }, "publication_mismatch"],
    [{ account: new Uint8Array(16) }, "wrong_signer"],
    [{ standings: [] }, "wrong_signer"],
  ] as const) {
    expect(codeOf(() => state.verifyDraft({ ...given, ...change }))).toBe(code);
  }
});

test("the figures of a part verify with a key of the hub, for one post of one account", () => {
  const state = ready();
  const { postId } = f.active;
  expect(state.verifyFigures(f.figuresRecord, postId, f.account)).toEqual({
    likes: 12,
    views: 340,
    takenAt: f.now - 60,
  });
  for (const [post, account, code] of [
    [f.image.postId, f.account, "publication_mismatch"],
    [postId, new Uint8Array(16), "publication_mismatch"],
    [postId.slice(1), f.account, "invalid_input"],
  ] as const) {
    expect(codeOf(() => state.verifyFigures(f.figuresRecord, post, account))).toBe(code);
  }
  const unknown = crypto.createViewerState(f.hubRootKey, () => f.now);
  expect(codeOf(() => unknown.verifyFigures(f.figuresRecord, postId, f.account))).toBe(
    "wrong_signer",
  );
});

test("the clock floor never goes back", () => {
  let time: UnixSeconds = f.now;
  const state = ready(() => time);
  expect(state.clockFloor).toBe(f.now);
  // A clock set back reads as the floor.
  time = unixSeconds(f.now - 10_000);
  expect(verify(state, f.active).postIdText).toBe(f.active.postIdText);
  expect(state.clockFloor).toBe(f.now);
  const restored = crypto.restoreViewerState(f.hubRootKey, state.exportForDeviceStorage(), () =>
    unixSeconds(0),
  );
  expect(restored.clockFloor).toBe(f.now);
});

test("a clock that reads milliseconds raises no floor", () => {
  const millis = (() => 1_700_000_000_000) as unknown as Clock;
  const state = crypto.createViewerState(f.hubRootKey, millis);
  expect(
    codeOf(() => state.addHubKeyCertificate(f.hubKeyCertificates[0] ?? new Uint8Array())),
  ).toBe("invalid_input");
  expect(state.clockFloor).toBe(0);
  const stored = ready().exportForDeviceStorage();
  expect(codeOf(() => crypto.restoreViewerState(f.hubRootKey, stored, millis))).toBe(
    "invalid_input",
  );
});

test("pins come from the directory or from the account itself", () => {
  const state = ready();
  expect(hexOf(state.pinnedRootKey(f.account) ?? new Uint8Array())).toBe(hexOf(f.accountRootKey));
  expect(state.pinnedRootKey(new Uint8Array(16))).toBeNull();
  const other = crypto.generateRootKey().verifyingKey;
  expect(codeOf(() => state.pinOwnRootKey(f.account, other))).toBe("root_key_changed");
});

test("stored state refuses damage and another hub", () => {
  const stored = ready().exportForDeviceStorage();
  const damaged = stored.slice();
  damaged[20] = (damaged[20] ?? 0) ^ 1;
  expect(codeOf(() => crypto.restoreViewerState(f.hubRootKey, damaged, fixed))).toBe(
    "state_corrupt",
  );
  const otherHub = crypto.generateRootKey().verifyingKey;
  expect(codeOf(() => crypto.restoreViewerState(otherHub, stored, fixed))).toBe("wrong_hub");
});

function rootKeyOf(phrase: string): RootKey {
  const read = crypto.readPhrase(phrase);
  if (!read.ok) throw new Error(read.fault.kind);
  return read.rootKey;
}

test("a lost root key is replaced with a yes for an organisation, and never for a person", () => {
  const state = ready();
  const successor = rootKeyOf(f.successorPhrase);
  const replacement = successor.replaceLost({
    account: f.account,
    hubRootKey: f.hubRootKey,
    oldRootKey: f.accountRootKey,
    previous: null,
    keep: [f.active.deviceKeyId],
    end: [],
    signedAt: f.now,
  });
  const statement = f.successorStatement;
  const served = { statement: toBase64Url(statement), changes: [toBase64Url(replacement)] };
  expect(codeOf(() => pinServedRootKey(state, f.account, served))).toBe("root_key_changed");
  expect(codeOf(() => state.pinRootKey(f.account, statement, [replacement]))).toBe(
    "root_key_replaced",
  );
  expect(state.lostKeyReplacedAt(f.account)).toBeNull();
  const agreed = state.statedRootKey(f.account, statement);
  state.pinReplacedRootKey(f.account, statement, [replacement], agreed);
  expect(hexOf(state.pinnedRootKey(f.account) ?? new Uint8Array())).toBe(
    hexOf(successor.verifyingKey),
  );
  expect(state.lostKeyReplacedAt(f.account)).toBe(f.now);
});

test("a replaced phrase signs nobody in", async () => {
  const served: Record<string, object> = {
    "account-lookups": { account: toHex(f.account) },
    "hub-keys": { certificates: f.hubKeyCertificates.map(toBase64Url) },
    "root-key": {
      statement: toBase64Url(f.successorStatement),
      changes: [changeToSuccessor(crypto, f)],
    },
  };
  const result = await signInWithPhrase(crypto, {
    baseUrl: "http://127.0.0.1",
    // The browser's cache holds the statement from before the change.
    fetch: async (url, { cache }) =>
      url.endsWith("/root-key") && cache !== "reload"
        ? Response.json({ statement: toBase64Url(f.rootKeyStatement), changes: [] })
        : Response.json(served[/hub-keys|root-key|account-lookups/.exec(url)?.[0] ?? ""]),
    hubRootKey: f.hubRootKey,
    store: new MemorySecretStore(),
    clock: fixed,
    phrase: f.accountPhrase,
  });
  expect(result).toEqual({ ok: false, step: "replaced", at: f.now - 60 });
});

/** The fixture's post as `GET /posts/{post_id}` answers it. */
const servedPost = () => ({
  post: toBase64Url(f.active.post),
  publication: toBase64Url(f.active.record),
  directory: {
    key_standings: [toBase64Url(f.active.standing)],
    hub_key_certificates: f.hubKeyCertificates.map(toBase64Url),
  },
});

test("a reader follows the root key changes the hub serves with the statement", async () => {
  const read = (rootKey: object) => {
    const client = createApiClient({
      baseUrl: "http://127.0.0.1",
      fetch: async (url) => Response.json(url.endsWith("/root-key") ? rootKey : servedPost()),
    });
    const viewer = crypto.createViewerState(f.hubRootKey, fixed);
    return readPost({ client, viewer, postId: hexOf(f.active.postId) });
  };
  const statement = toBase64Url(f.successorStatement);
  // The replaced root key certified the device that signed the post.
  expect(await read({ statement, changes: [changeToSuccessor(crypto, f)] })).toMatchObject({
    kind: "verified",
  });
  expect(await read({ statement, changes: [] })).toEqual({ kind: "unverified" });
  // The browser still has the answer from before the hub served changes.
  expect(await read({ statement: toBase64Url(f.rootKeyStatement) })).toMatchObject({
    kind: "verified",
  });
});

describe("a hub too busy to say a root key", () => {
  // The transport settles on real ticks; only the pauses are fake.
  beforeEach(() => jest.useFakeTimers({ doNotFake: ["nextTick", "setImmediate"] }));
  afterEach(() => jest.useRealTimers());
  /** Lets the transport go on, after `each`, until `met`. A read takes far fewer than 1000 turns. */
  async function until(met: () => boolean, each = () => {}) {
    for (let turns = 0; !met(); turns++) {
      if (turns === 1000) throw new Error("the read did not get there");
      each();
      await new Promise((resolve) => setImmediate(resolve));
    }
  }

  /** Reads a post from a hub that answers `busy` to the first `busy` reads of the root key. */
  function reading(busy: number, signal?: AbortSignal) {
    const asked = { times: 0 };
    const client = createApiClient({
      baseUrl: "http://127.0.0.1",
      fetch: async (url, init) => {
        init.signal?.throwIfAborted();
        if (!url.endsWith("/root-key")) return Response.json(servedPost());
        if (asked.times++ >= busy) {
          return Response.json({ statement: toBase64Url(f.rootKeyStatement), changes: [] });
        }
        const problem = { type: "about:blank", title: "Busy", status: 503, code: "busy" };
        const headers = { "content-type": "application/problem+json" };
        return new Response(JSON.stringify(problem), { status: 503, headers });
      },
    });
    const viewer = crypto.createViewerState(f.hubRootKey, fixed);
    const postId = hexOf(f.active.postId);
    const read = readPost({ client, viewer, postId, ...(signal && { signal }) });
    return { asked, read };
  }

  test.each([
    ["for a moment", 2, "verified", 3],
    // Three times, and once by `checkWithPins` for what failed.
    ["for good", Number.POSITIVE_INFINITY, "unverified", 4],
  ])("is asked again, but not for ever: busy %s", async (_label, busy, kind, times) => {
    const { asked, read } = reading(busy);
    let done = false;
    void read.finally(() => {
      done = true;
    });
    await until(
      () => done,
      () => jest.runOnlyPendingTimers(),
    );
    expect(await read).toMatchObject({ kind });
    expect(asked.times).toBe(times);
  });

  test("is left at once when the reader aborts", async () => {
    const stop = new AbortController();
    const { asked, read } = reading(Number.POSITIVE_INFINITY, stop.signal);
    await until(() => jest.getTimerCount() > 0);
    stop.abort();
    expect(await read).toMatchObject({ kind: "failed", error: { aborted: true } });
    expect(asked.times).toBe(1);
  });
});

describe("protocol times at the JavaScript bound", () => {
  const b = f.boundary;
  const atBound: Clock = () => b.now;

  function readyAtBound(): ViewerState {
    const state = crypto.createViewerState(f.hubRootKey, atBound);
    for (const certificate of b.hubKeyCertificates) state.addHubKeyCertificate(certificate);
    state.pinRootKey(f.account, b.rootKeyStatement, []);
    return state;
  }

  test("a post at the bound verifies with its times", () => {
    const post = verify(readyAtBound(), b.atBound);
    expect([post.createdAt, post.receivedAt, post.publishedAt]).toEqual([
      maxUnixSeconds,
      maxUnixSeconds,
      maxUnixSeconds,
    ]);
  });

  test("a publication time past the bound fails instead of leaving the range", () => {
    // Valid for the viewer: within the clock skew of its reading.
    expect(codeOf(() => verify(readyAtBound(), b.publishedPastBound))).toBe("invalid_input");
  });

  test("an author's creation time past the bound fails instead of leaving the range", () => {
    expect(codeOf(() => verify(readyAtBound(), b.createdPastBound))).toBe("invalid_input");
  });

  test("a stored floor at the bound restores, and one past it fails", () => {
    const restored = crypto.restoreViewerState(f.hubRootKey, b.floorAtBound, fixed);
    expect(restored.clockFloor).toBe(maxUnixSeconds);
    expect(codeOf(() => crypto.restoreViewerState(f.hubRootKey, b.floorPastBound, fixed))).toBe(
      "invalid_input",
    );
  });
});

test("a moderator's read of a post says who paid for it, and nobody where it does not verify", async () => {
  const signer = crypto
    .generateStaffKey()
    .staffSigner({ hubRootKey: f.hubRootKey, staffId: "5f".repeat(16) });
  const read = async (postId: string) => {
    const body = {
      ...{ author: toHex(f.account), state: "published", manifest: null, delisted: [] },
      post: toBase64Url(f.active.post),
      record: toBase64Url(f.active.record),
      directory: { key_standings: [toBase64Url(f.active.standing)], hub_key_certificates: [] },
      paid_by: "0b".repeat(16),
    };
    const fetch = async () => Response.json(body);
    const staff = new StaffClient({ baseUrl: "https://hub.example", signer, fetch });
    const directory = createApiClient({ baseUrl: "https://hub.example", fetch });
    const author = toHex(f.account);
    const viewer = ready();
    return staff.casePost({ caseId: "9a".repeat(16), postId, author, viewer, directory });
  };
  const paid = await read(f.active.postIdText);
  expect([paid.read.kind, paid.paidBy]).toEqual(["verified", "0b".repeat(16)]);
  const other = await read("01".repeat(33));
  expect([other.read.kind, other.paidBy]).toEqual(["unverified", undefined]);
});
