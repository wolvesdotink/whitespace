import { readFileSync } from "node:fs";
import { join } from "node:path";
import {
  fromHex,
  toBase64Url,
  type UnixSeconds,
  unixSeconds,
  type WhitespaceCrypto,
} from "../src/index.ts";

interface PublishedJson {
  post: string;
  post_id: string;
  record: string;
  standing: string;
  device_key_id: string;
  manifest?: string;
}

interface PublishedStoryJson {
  story: string;
  story_id: string;
  record: string;
  manifest: string;
  standing: string;
  image_original: string;
}

interface FixtureJson {
  now: number;
  hub_root_key: string;
  hub_key_certificates: string[];
  account: string;
  account_root_key: string;
  root_key_statement: string;
  account_phrase: string;
  successor_phrase: string;
  successor_statement: string;
  came_back: {
    recovery: string;
    ended_standing: string;
    published: PublishedJson;
    terms_signature: string;
  };
  receiving_key: string;
  opener_request: string;
  active: PublishedJson;
  revoked: PublishedJson;
  image: PublishedJson;
  image_story: PublishedStoryJson;
  terms: string;
  terms_signature: string;
  figures_record: string;
  provider: { id: string; entry: string; addresses: string[] };
  boundary: BoundaryJson;
}

interface BoundaryJson {
  now: number;
  hub_key_certificates: string[];
  root_key_statement: string;
  at_bound: PublishedJson;
  published_past_bound: PublishedJson;
  created_past_bound: PublishedJson;
  floor_at_bound: string;
  floor_past_bound: string;
}

/**
 * Answers for a viewer whose clock reads `maxUnixSeconds`, with the keys and
 * the hub of the main fixture. Two posts carry a time one second past it,
 * within the allowed clock skew, and one stored state has a floor past it.
 */
export interface Boundary {
  now: UnixSeconds;
  hubKeyCertificates: Uint8Array[];
  rootKeyStatement: Uint8Array;
  atBound: Published;
  publishedPastBound: Published;
  createdPastBound: Published;
  floorAtBound: Uint8Array;
  floorPastBound: Uint8Array;
}

export interface Published {
  post: Uint8Array;
  postIdText: string;
  postId: Uint8Array;
  record: Uint8Array;
  standing: Uint8Array;
  deviceKeyId: Uint8Array;
  /** The manifest the post names, for a post with images. */
  manifest?: Uint8Array;
}

export interface PublishedStory {
  story: Uint8Array;
  storyIdText: string;
  record: Uint8Array;
  manifest: Uint8Array;
  standing: Uint8Array;
  imageOriginal: string;
}

export interface Fixture {
  now: UnixSeconds;
  hubRootKey: Uint8Array;
  hubKeyCertificates: Uint8Array[];
  account: Uint8Array;
  accountRootKey: Uint8Array;
  rootKeyStatement: Uint8Array;
  /** The recovery phrases of the account's root key and of the one after it. */
  accountPhrase: string;
  successorPhrase: string;
  /** The hub's statement once the root key after it has taken over. */
  successorStatement: Uint8Array;
  /** What the hub serves after the account came back by mail with that root key. */
  cameBack: {
    /** The way back, the only change of the root key, signed 300 seconds before `now`. */
    recovery: Uint8Array;
    /** The standing of the device that signed `active`, which the way back ended. */
    endedStanding: Uint8Array;
    /** A post by the device that the new root key certified. */
    published: Published;
    /** The signature of that device under `terms`. */
    termsSignature: Uint8Array;
  };
  /** The receiving key envelope of the device that signed `active`. */
  receivingKey: Uint8Array;
  /** The request of the same device for the key file of 32 bytes 2, named "two". */
  openerRequest: Uint8Array;
  active: Published;
  revoked: Published;
  /** A post with text and one image, with its manifest. */
  image: Published;
  /** An image story with its expiring manifest and publication record. */
  imageStory: PublishedStory;
  /** Terms between the account, first, and another one, and its signature under them. */
  terms: Uint8Array;
  termsSignature: Uint8Array;
  figuresRecord: Uint8Array;
  /** A provider entry the hub directory key signed, and the addresses it states. */
  provider: { id: string; entry: Uint8Array; addresses: string[] };
  boundary: Boundary;
}

function published(p: PublishedJson): Published {
  return {
    post: fromHex(p.post),
    postIdText: p.post_id,
    postId: fromHex(p.post_id),
    record: fromHex(p.record),
    standing: fromHex(p.standing),
    deviceKeyId: fromHex(p.device_key_id),
    ...(p.manifest !== undefined && { manifest: fromHex(p.manifest) }),
  };
}

/**
 * The fixture that crates/ws-ffi/tests/viewer.rs writes and checks: a post
 * and the directory answers a viewer needs, signed from test seeds.
 */
export function loadFixture(): Fixture {
  const json = JSON.parse(
    readFileSync(join(__dirname, "fixtures", "viewer.json"), "utf8"),
  ) as FixtureJson;
  return {
    now: unixSeconds(json.now),
    hubRootKey: fromHex(json.hub_root_key),
    hubKeyCertificates: json.hub_key_certificates.map(fromHex),
    account: fromHex(json.account),
    accountRootKey: fromHex(json.account_root_key),
    rootKeyStatement: fromHex(json.root_key_statement),
    accountPhrase: json.account_phrase,
    successorPhrase: json.successor_phrase,
    successorStatement: fromHex(json.successor_statement),
    cameBack: {
      recovery: fromHex(json.came_back.recovery),
      endedStanding: fromHex(json.came_back.ended_standing),
      published: published(json.came_back.published),
      termsSignature: fromHex(json.came_back.terms_signature),
    },
    receivingKey: fromHex(json.receiving_key),
    openerRequest: fromHex(json.opener_request),
    active: published(json.active),
    revoked: published(json.revoked),
    image: published(json.image),
    imageStory: {
      story: fromHex(json.image_story.story),
      storyIdText: json.image_story.story_id,
      record: fromHex(json.image_story.record),
      manifest: fromHex(json.image_story.manifest),
      standing: fromHex(json.image_story.standing),
      imageOriginal: json.image_story.image_original,
    },
    terms: fromHex(json.terms),
    termsSignature: fromHex(json.terms_signature),
    figuresRecord: fromHex(json.figures_record),
    provider: {
      id: json.provider.id,
      entry: fromHex(json.provider.entry),
      addresses: json.provider.addresses,
    },
    boundary: {
      now: unixSeconds(json.boundary.now),
      hubKeyCertificates: json.boundary.hub_key_certificates.map(fromHex),
      rootKeyStatement: fromHex(json.boundary.root_key_statement),
      atBound: published(json.boundary.at_bound),
      publishedPastBound: published(json.boundary.published_past_bound),
      createdPastBound: published(json.boundary.created_past_bound),
      floorAtBound: fromHex(json.boundary.floor_at_bound),
      floorPastBound: fromHex(json.boundary.floor_past_bound),
    },
  };
}

/** Bytes as a string of hex, to search other text for them. */
export function hexOf(bytes: Uint8Array): string {
  return Buffer.from(bytes).toString("hex");
}

/**
 * Every form in which ordinary output could show `secret`: hex in either
 * case, base64 and base64url, decimal numbers as JSON and Node's inspection
 * write them, and Node's `<Buffer 0c 22 ...>` (found as hex once whitespace
 * is removed). Each is made from 24-byte windows at three offsets, so a
 * secret inside longer bytes is found at any base64 alignment, and 24 bytes
 * are too many to match by chance.
 */
function forms(secret: Uint8Array): { plain: string[]; squashed: RegExp[] } {
  const plain: string[] = [];
  const squashed: RegExp[] = [];
  for (const offset of [0, 1, 2]) {
    const w = Buffer.from(secret.subarray(offset, offset + 24));
    const hex = w.toString("hex");
    plain.push(hex, hex.toUpperCase());
    // The middle of an encoding does not depend on what comes before.
    plain.push(w.toString("base64").slice(4, 28), w.toString("base64url").slice(4, 28));
    const numbers = [...w];
    // `[12,34]` from JSON, `[ 12, 34 ]` or columns from inspection.
    squashed.push(new RegExp(`(^|\\D)${numbers.join(",")}(\\D|$)`));
    // `{"0":12,"1":34}`, JSON of a typed array, at any index.
    squashed.push(new RegExp(numbers.map((n) => `"?\\d+"?:${n}`).join(",")));
    // Hex with any separators removed, such as `<Buffer 0c 22>`.
    squashed.push(new RegExp(hex, "i"));
  }
  return { plain, squashed };
}

/** Whether `haystack` shows `secret` in any form of `forms`. */
export function contains(haystack: string, needle: Uint8Array): boolean {
  const { plain, squashed } = forms(needle);
  const compact = haystack.replace(/\s+/g, "");
  return plain.some((form) => haystack.includes(form)) || squashed.some((re) => re.test(compact));
}

/** The change from the account's root key to its successor, as the hub serves it. */
export function changeToSuccessor(crypto: WhitespaceCrypto, f: Fixture): string {
  const rootKeyOf = (phrase: string) => {
    const read = crypto.readPhrase(phrase);
    if (!read.ok) throw new Error(read.fault.kind);
    return read.rootKey;
  };
  const change = rootKeyOf(f.accountPhrase).change({
    account: f.account,
    hubRootKey: f.hubRootKey,
    newRootKey: rootKeyOf(f.successorPhrase),
    previous: null,
    keep: [f.active.deviceKeyId],
    end: [f.revoked.deviceKeyId],
    signedAt: unixSeconds(f.now - 60),
  });
  return toBase64Url(change);
}
