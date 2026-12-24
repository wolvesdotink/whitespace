// What a side of a collaboration may believe of its terms: the fixture's
// terms and its signature under them, from a hub that tells the truth and
// from one that lies. The fixture has a signature of the first side under one
// version only, so a viewer that takes STAND_IN has the others.

import { createApiClient } from "@whitespace/api-client";
import {
  fromBase64,
  loadCrypto,
  readTermsOf,
  signTermsOf,
  toBase64Url,
  toHex,
  type WhitespaceCrypto,
} from "../src/index.ts";
import { changeToSuccessor, loadFixture } from "./helpers.ts";
import { problem } from "./world.ts";

const f = loadFixture();
const REQUEST = "07".repeat(16);
const FIRST = toHex(f.account);
const SECOND = "bd".repeat(16);
const STAND_IN = new Uint8Array([1]);

let crypto: WhitespaceCrypto;
beforeAll(async () => {
  crypto = await loadCrypto();
});

const signature = (side: "first" | "second", account: string, envelope = f.termsSignature) => ({
  side,
  account,
  signature: toBase64Url(envelope),
  received_at: f.now,
});

/** The fixture's version, signed by its first side, with `change`. */
const version = (change: object = {}) => ({
  number: 2,
  written_by: "second",
  written_at: f.now,
  note: "",
  terms: toBase64Url(f.terms),
  signatures: [signature("first", FIRST)],
  ...change,
});

/** The fixture's terms with other bytes from `at` on. */
function changed(at: number, bytes: readonly number[]): string {
  const terms = f.terms.slice();
  terms.set(bytes, at);
  return toBase64Url(terms);
}

/** Reads `versions` for the first side, from a hub that answers `other` for a path instead of its own. */
async function read(
  versions: readonly object[],
  other: Record<string, (cache?: RequestCache) => Response> = {},
  standIn?: { readonly forItself: boolean },
  removed = false,
) {
  const directory = `/directory/accounts/${FIRST}`;
  const answers: Record<string, object> = {
    [`/collaborations/requests/${REQUEST}/terms`]: {
      side: "first",
      holds: 9,
      project: null,
      ...(removed && { removed }),
      versions,
    },
    "/directory/hub-keys": { certificates: f.hubKeyCertificates.map(toBase64Url) },
    [`${directory}/root-key`]: { statement: toBase64Url(f.rootKeyStatement), changes: [] },
    [`${directory}/key-standings`]: { answers: [toBase64Url(f.active.standing)] },
    [`/directory/accounts/${SECOND}/key-standings`]: { answers: [] },
    [`/directory/accounts/${SECOND}/root-key`]: {
      statement: toBase64Url(f.rootKeyStatement),
      changes: [],
    },
  };
  const client = createApiClient({
    baseUrl: "https://hub.test",
    signer: () => "c2ln",
    fetch: async (url, init) => {
      const { pathname } = new URL(String(url));
      const answer = answers[pathname];
      if (answer === undefined) throw new Error(`no answer for ${pathname}`);
      // The browser's cache holds key standings from before the device signed in.
      if (pathname.endsWith("/key-standings") && init?.cache !== "reload")
        return Response.json({ answers: [] });
      return other[pathname]?.(init?.cache) ?? Response.json(answer);
    },
  });
  const viewer = crypto.createViewerState(f.hubRootKey, () => f.now);
  const verify = viewer.verifyTerms.bind(viewer);
  viewer.verifyTerms = (given) =>
    standIn !== undefined && given.signature.length === STAND_IN.length
      ? { signedAt: f.now, ...standIn }
      : verify(given);
  return readTermsOf({ client, crypto, viewer, account: FIRST, request: REQUEST });
}

/** The versions of a read that went through, and the one that holds. */
async function shown(...given: Parameters<typeof read>) {
  const answer = await read(...given);
  if (!answer.ok) throw answer.error;
  return answer.read;
}

const both = [signature("first", FIRST), signature("second", SECOND, STAND_IN)];

test("a signature under these terms counts, and one side alone makes nothing hold", async () => {
  const { versions, holds } = await shown([version()]);
  expect(versions[0]).toMatchObject({
    number: 2,
    writtenBy: "second",
    terms: { title: "The harbour", accounts: { first: FIRST, second: SECOND } },
    signatures: { first: "verified", second: "missing" },
  });
  // The hub said that version 9 holds.
  expect(holds).toBeNull();
});

test("the read says that a moderator removed the request", async () => {
  expect((await shown([version()])).removed).toBe(false);
  expect((await shown([], {}, undefined, true)).removed).toBe(true);
});

test("the newest version with verified signatures of both sides holds", async () => {
  const older = version({
    number: 1,
    terms: changed(20, [1]),
    signatures: [signature("first", FIRST, STAND_IN), signature("second", SECOND, STAND_IN)],
  });
  const signed = { forItself: true };
  expect((await shown([version({ signatures: both }), older], {}, signed)).holds).toBe(2);
  expect((await shown([version(), older], {}, signed)).holds).toBe(1);
});

test("a signature that somebody else made for a side does not count", async () => {
  const { versions, holds } = await shown(
    [version({ signatures: both })],
    {},
    { forItself: false },
  );
  expect(versions[0]?.signatures).toEqual({ first: "verified", second: "failed" });
  expect(holds).toBeNull();
});

test.each([
  ["another request", version({ terms: changed(1, [8]) })],
  ["another number", version({ number: 3 })],
  ["another reader", version({ terms: changed(21, [0]) })],
  ["bytes that are no terms", version({ terms: "AAAA" })],
  ["text that is no base64url", version({ terms: "?" })],
])("terms of %s are not shown, and no signature under them counts", async (_, served) => {
  const { versions } = await shown([served]);
  expect(versions[0]).toMatchObject({ terms: null, signatures: { first: "failed" } });
});

test("a version between other people than the newest is not shown", async () => {
  const older = version({ number: 1, terms: changed(20, [1]), signatures: [] });
  const strange = f.terms.slice();
  strange.set([1], 20);
  strange.set([0], 37);
  const { versions } = await shown([version(), older]);
  expect(versions[1]?.terms).toMatchObject({ number: 1 });
  const lie = await shown([version(), { ...older, terms: toBase64Url(strange) }]);
  expect(lie.versions[1]?.terms).toBeNull();
});

test("a signature counts whose root key was replaced after the browser kept its statement", async () => {
  const statement = toBase64Url(f.successorStatement);
  const { versions } = await shown([version()], {
    [`/directory/accounts/${FIRST}/root-key`]: (cache) =>
      Response.json({
        statement,
        changes: cache === "reload" ? [changeToSuccessor(crypto, f)] : [],
      }),
  });
  expect(versions[0]?.signatures.first).toBe("verified");
});

const STANDINGS = `/directory/accounts/${FIRST}/key-standings`;

test("the signature of a deleted account is neither true nor false", async () => {
  const deleted = { [STANDINGS]: () => problem(404, "unknown_account") };
  const { versions, holds } = await shown([version({ signatures: both })], deleted, {
    forItself: true,
  });
  expect(versions[0]?.signatures).toEqual({ first: "gone", second: "verified" });
  expect(holds).toBeNull();
});

test.each([
  ["the keys of who signed", STANDINGS],
  ["their root key", `/directory/accounts/${FIRST}/root-key`],
  ["the keys of the hub", "/directory/hub-keys"],
])("without an answer for %s the read fails, and calls no signature false", async (_, path) => {
  const answer = await read([version()], { [path]: () => problem(500, "internal") });
  expect(answer.ok).toBe(false);
});

test("signs the exact bytes that were read, with the number of their version", async () => {
  const { versions, side } = await shown([version({ signatures: [] })]);
  const [read] = versions;
  if (read === undefined) throw new Error("no version");
  const sent: { url: string; body: { number: number; signature: string } }[] = [];
  const client = createApiClient({
    baseUrl: "https://hub.test",
    signer: () => "c2ln",
    fetch: async (url, init) => {
      sent.push({ url: String(url), body: await new Response(init?.body).json() });
      return problem(409, "terms_changed");
    },
  });
  const session = crypto.generateSession(f.account, f.hubRootKey);
  const signing = { client, session, request: REQUEST, side, signedAt: f.now };
  expect(await signTermsOf({ ...signing, version: read })).toMatchObject({ ok: false });
  expect(sent[0]?.url).toBe(`https://hub.test/collaborations/requests/${REQUEST}/signatures`);
  expect(sent[0]?.body.number).toBe(2);
  // The payload ends with the terms and the empty list of extensions.
  expect(toHex(fromBase64(sent[0]?.body.signature ?? ""))).toContain(toHex(f.terms));
  await expect(signTermsOf({ ...signing, version: { ...read, terms: null } })).rejects.toThrow();
  expect(sent).toHaveLength(1);
});
