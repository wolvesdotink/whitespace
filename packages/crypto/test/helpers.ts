import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fromHex } from "../src/index.ts";

interface PublishedJson {
  post: string;
  post_id: string;
  record: string;
  standing: string;
  device_key_id: string;
}

interface FixtureJson {
  now: number;
  hub_root_key: string;
  hub_key_certificates: string[];
  account: string;
  account_root_key: string;
  root_key_statement: string;
  active: PublishedJson;
  revoked: PublishedJson;
}

export interface Published {
  post: Uint8Array;
  postIdText: string;
  postId: Uint8Array;
  record: Uint8Array;
  standing: Uint8Array;
  deviceKeyId: Uint8Array;
}

export interface Fixture {
  now: number;
  hubRootKey: Uint8Array;
  hubKeyCertificates: Uint8Array[];
  account: Uint8Array;
  accountRootKey: Uint8Array;
  rootKeyStatement: Uint8Array;
  active: Published;
  revoked: Published;
}

function published(p: PublishedJson): Published {
  return {
    post: fromHex(p.post),
    postIdText: p.post_id,
    postId: fromHex(p.post_id),
    record: fromHex(p.record),
    standing: fromHex(p.standing),
    deviceKeyId: fromHex(p.device_key_id),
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
    now: json.now,
    hubRootKey: fromHex(json.hub_root_key),
    hubKeyCertificates: json.hub_key_certificates.map(fromHex),
    account: fromHex(json.account),
    accountRootKey: fromHex(json.account_root_key),
    rootKeyStatement: fromHex(json.root_key_statement),
    active: published(json.active),
    revoked: published(json.revoked),
  };
}

/** Bytes as a string of hex, to search other text for them. */
export function hexOf(bytes: Uint8Array): string {
  return Buffer.from(bytes).toString("hex");
}

/** Whether `haystack` holds `needle` in hex, base64 or base64url. */
export function contains(haystack: string, needle: Uint8Array): boolean {
  const buffer = Buffer.from(needle);
  // A 24-byte window is enough to find the secret and too long to match by chance.
  const windows = [buffer.subarray(4, 28), buffer.subarray(buffer.length - 24)];
  return windows.some(
    (w) =>
      haystack.includes(w.toString("hex")) ||
      haystack.toLowerCase().includes(w.toString("hex")) ||
      haystack.includes(w.toString("base64").slice(4, 28)) ||
      haystack.includes(w.toString("base64url").slice(4, 28)),
  );
}
