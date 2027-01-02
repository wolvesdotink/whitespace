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
/** Signs for the second side where that is an organisation. */
const MEMBER = "be".repeat(16);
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

const ROOT_KEY = { statement: toBase64Url(f.rootKeyStatement), changes: [] };
const rootKeyOf = (account: string) => ({ account, ...ROOT_KEY });

/** Reads `versions` for the first side, from a hub that answers `other` for a path instead of its own. */
async function read(
  versions: readonly object[],
  other: Record<string, (cache?: RequestCache) => Response> = {},
  standIn?: { readonly forItself: boolean },
  removed = false,
  sides: { readonly organisations?: readonly string[]; readonly organisation?: string } = {},
) {
  const directory = `/directory/accounts/${FIRST}`;
  const answers: Record<string, object> = {
    [`/collaborations/requests/${REQUEST}/terms`]: {
      side: "first",
      holds: 9,
      project: null,
      ...(removed && { removed }),
      organisations: sides.organisations ?? [],
      versions,
    },
    "/directory/hub-keys": { certificates: f.hubKeyCertificates.map(toBase64Url) },
    [`${directory}/root-key`]: ROOT_KEY,
    [`${directory}/key-standings`]: { answers: [toBase64Url(f.active.standing)] },
    "/directory/root-keys": { root_keys: [FIRST, SECOND, MEMBER].map(rootKeyOf) },
  };
  for (const account of [SECOND, MEMBER]) {
    answers[`/directory/accounts/${account}/key-standings`] = { answers: [] };
    answers[`/directory/accounts/${account}/root-key`] = ROOT_KEY;
  }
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
  viewer.verifyTerms = (given, cameBack) =>
    standIn !== undefined && given.signature.length === STAND_IN.length
      ? { signedAt: f.now, cameBackAt: null, ...standIn }
      : verify(given, cameBack);
  const { organisation } = sides;
  return readTermsOf({
    client,
    crypto,
    viewer,
    request: REQUEST,
    ...(organisation === undefined ? { account: FIRST } : { account: SECOND, organisation }),
  });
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

test.each([
  ["an organisation, by a member", true, false, "verified"],
  ["an organisation, by its own account", true, true, "failed"],
  ["a person, by themselves", false, true, "verified"],
  ["a person, by somebody else", false, false, "failed"],
] as const)("a signature for %s: %#", async (_, isOrganisation, forItself, state) => {
  const sides = { organisations: isOrganisation ? ["second"] : [] };
  const signer = forItself ? SECOND : MEMBER;
  const signatures = [signature("first", FIRST), signature("second", signer, STAND_IN)];
  const read = await shown([version({ signatures })], {}, { forItself }, false, sides);
  expect(read.versions[0]?.signatures).toEqual({ first: "verified", second: state });
  expect(read.versions[0]?.signers).toEqual({ first: FIRST, second: signer });
  expect(read.organisations).toEqual({ first: false, second: isOrganisation });
});

test("the hub cannot make a person who reads an organisation, nor the other way round", async () => {
  // The first side is the reader: its own signature counts only as the device knows it.
  const lie = await shown([version()], {}, undefined, false, { organisations: ["first"] });
  expect(lie.versions[0]?.signatures.first).toBe("verified");
  const acting = { organisation: FIRST, organisations: [] };
  const own = await shown([version()], {}, undefined, false, acting);
  expect(own.versions[0]?.terms?.title).toBe("The harbour");
  expect(own.versions[0]?.signatures.first).toBe("failed");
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

test("signatures from before and after a way back by mail hold, and carry its date", async () => {
  const recovered = {
    statement: toBase64Url(f.successorStatement),
    changes: [toBase64Url(f.cameBack.recovery)],
  };
  const { endedStanding, published, termsSignature } = f.cameBack;
  const answers = [endedStanding, published.standing].map(toBase64Url);
  const hub = {
    [`/directory/accounts/${FIRST}/root-key`]: () => Response.json(recovered),
    [`/directory/accounts/${FIRST}/key-standings`]: () => Response.json({ answers }),
  };
  const before = { ...signature("first", FIRST), received_at: f.now - 600 };
  for (const one of [before, signature("first", FIRST, termsSignature)]) {
    const { versions } = await shown([version({ signatures: [one] })], hub);
    expect(versions[0]?.signatures.first).toBe("verified");
    expect(versions[0]?.cameBackAt).toEqual({ first: f.now - 300, second: null });
  }
  const { versions } = await shown([version()]);
  expect(versions[0]?.cameBackAt).toEqual({ first: null, second: null });
});

const STANDINGS = `/directory/accounts/${FIRST}/key-standings`;

const [ours, theirs] = both;
const byMember = (side: "first" | "second") => signature(side, MEMBER, STAND_IN);
const forSecond = { organisations: ["second"] };
const acting = { organisation: FIRST };

// The first side reads. The hub answers that each account in `deleted` is.
test.each([
  ["the other side is deleted", both, [SECOND], {}, "verified", "gone", 2],
  [
    "so is who signed for that organisation",
    [ours, byMember("second")],
    [MEMBER],
    forSecond,
    "verified",
    "gone",
    2,
  ],
  ["the reader never signed", [theirs], [SECOND], {}, "missing", "gone", null],
  ["the hub calls the reader deleted", both, [FIRST], {}, "failed", "verified", null],
  [
    "it makes up who signed for the reader",
    [byMember("first"), theirs],
    [MEMBER],
    {},
    "failed",
    "verified",
    null,
  ],
  [
    "it makes up who signed for the other person",
    [ours, byMember("second")],
    [MEMBER],
    {},
    "verified",
    "failed",
    null,
  ],
  [
    "it lets an organisation sign for itself",
    both,
    [SECOND],
    forSecond,
    "verified",
    "failed",
    null,
  ],
  [
    "who signed for the reader's organisation is deleted",
    [byMember("first"), theirs],
    [MEMBER],
    acting,
    "gone",
    "verified",
    null,
  ],
] as const)(
  "the word of the hub that an account is deleted makes terms hold only beside the reader's own signature: %s",
  async (_, signatures, deleted, sides, first, second, expected) => {
    const gone = Object.fromEntries(
      deleted.map((account) => [
        `/directory/accounts/${account}/key-standings`,
        () => problem(404, "unknown_account"),
      ]),
    );
    const given = [[version({ signatures })], gone, { forItself: true }, false, sides] as const;
    const { versions, holds } = await shown(...given);
    expect(versions[0]?.signatures).toEqual({ first, second });
    expect(holds).toBe(expected);
  },
);

test.each([
  ["the keys of who signed", STANDINGS],
  ["their root key", `/directory/accounts/${FIRST}/root-key`],
  ["the keys of the hub", "/directory/hub-keys"],
  // The account was deleted after the hub answered for its device keys.
  ["one root key of two", "/directory/root-keys", both, { root_keys: [rootKeyOf(SECOND)] }],
  ["any root key", "/directory/root-keys", both, null],
])("without an answer for %s the read fails, and calls no signature false", async (...given) => {
  const [, path, signatures = [signature("first", FIRST)], body] = given;
  const answers = () => (body === undefined ? problem(500, "internal") : Response.json(body));
  const answer = await read([version({ signatures })], { [path]: answers });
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
