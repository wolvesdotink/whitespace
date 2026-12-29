// Signed posts and the directory answers that verify them, from the fixture
// that crates/ws-ffi/tests/viewer.rs signs from test seeds. A session test
// gives them to the fake hub, as is or changed, to play a hub that tells
// the truth or one that lies.

import { fromHex, toBase64Url, unixSeconds, type WhitespaceCrypto } from "@whitespace/crypto";
import fixture from "@whitespace/crypto/test-viewer-fixture";

const b64 = (hex: string) => toBase64Url(fromHex(hex));

/** The time the fixture was signed for, in seconds since the Unix epoch. */
export const SIGNED_AT = fixture.now;
/** The hub root key the fixture's answers are signed under. */
export const HUB_ROOT_KEY = fromHex(fixture.hub_root_key);
/** The account that wrote the fixture's post. */
export const AUTHOR = fixture.account;
/** The author's root key, which the author's own devices hold first hand. */
export const AUTHOR_ROOT_KEY = fromHex(fixture.account_root_key);
/** A provider, and its entry in the hub's key directory, as `GET /directory/providers/{id}` serves it. */
export const PROVIDER_ID = fixture.provider.id;
export const PROVIDER_ENTRY = b64(fixture.provider.entry);
/** The addresses the provider's entry names. */
export const PROVIDER_ADDRESSES: readonly string[] = fixture.provider.addresses;
/** The hub's statement of the author's root key, as the directory serves it. */
export const ROOT_KEY_STATEMENT = b64(fixture.root_key_statement);
/** The hub's statement once another root key has taken the author's account over. */
export const SUCCESSOR_STATEMENT = b64(fixture.successor_statement);
function rootKeyOf(crypto: WhitespaceCrypto, phrase: string) {
  const read = crypto.readPhrase(phrase);
  if (!read.ok) throw new Error(read.fault.kind);
  return read.rootKey;
}
/** The change to that root key, which keeps the device that signed the active post. */
export function rootKeyChange(crypto: WhitespaceCrypto): string {
  const change = rootKeyOf(crypto, fixture.account_phrase).change({
    account: fromHex(AUTHOR),
    hubRootKey: HUB_ROOT_KEY,
    newRootKey: rootKeyOf(crypto, fixture.successor_phrase),
    previous: null,
    keep: [fromHex(fixture.active.device_key_id)],
    end: [],
    signedAt: unixSeconds(SIGNED_AT),
  });
  return toBase64Url(change);
}
/**
 * What the hub serves of the same author after they came back by mail: the
 * change to that root key, when it was signed, the page with what they
 * published before, and the one with what their new device published.
 */
export const CAME_BACK = {
  change: b64(fixture.came_back.recovery),
  at: SIGNED_AT - 300,
  before: () => signedPage({ standings: [b64(fixture.came_back.ended_standing)] }),
  after: () => {
    const { post, post_id, record, standing } = fixture.came_back.published;
    const page = signedPage({ standings: [b64(standing)] });
    const posts = page.posts.map((shown) => ({
      ...shown,
      ...{ post: b64(post), post_id, publication: b64(record) },
    }));
    return { ...page, posts };
  },
};
/** The id of the fixture's post signed by a revoked device key. */
export const REVOKED_POST_ID = fixture.revoked.post_id;
/** The text of the fixture's post. */
export const TEXT = "Hello from the fixture.";
/** The id of the fixture's post with an image. */
export const IMAGE_POST_ID = fixture.image.post_id;
/** The text of the fixture's post with an image, and the image's alt text. */
export const IMAGE_TEXT = "A photo from the fixture.";
export const IMAGE_ALT = "A grey square.";

/**
 * The fixture's posts: `active` is signed by a device key in good
 * standing, `revoked` by one whose revocation the standing records, and
 * `image`, with a text block and an image block, by the key in good
 * standing, naming a manifest that key signed.
 */
export type Entry = "active" | "revoked" | "image";

/** The post envelope, with the account it claims replaced by `account` if given. */
function envelope(entry: Entry, account?: string): string {
  const bytes = fromHex(fixture[entry].post);
  // The account field follows the 42 bytes of the envelope header and the
  // version byte (posts protocol section 7).
  if (account !== undefined) bytes.set(fromHex(account), 43);
  return toBase64Url(bytes);
}

/** The manifest the fixture's `entry` names, as the hub serves it, or null. */
function manifestOf(entry: Entry): string | null {
  return entry === "image" ? b64(fixture.image.manifest) : null;
}

/**
 * A page with the fixture's posts, as `GET /posts/feed` or
 * `GET /posts/by-account/{account}` serves it: by default the active one.
 * `claim` makes each envelope name another author; `standings` replaces
 * the key standings, which are otherwise those of the entries.
 * `withoutManifests` serves each post without the manifest it names.
 */
export function signedPage({
  claim,
  standings,
  entries = ["active"],
  withoutManifests = false,
}: {
  claim?: string;
  standings?: string[];
  entries?: readonly Entry[];
  withoutManifests?: boolean;
} = {}) {
  return {
    posts: entries.map((entry) => ({
      post: envelope(entry, claim),
      post_id: fixture[entry].post_id,
      publication: b64(fixture[entry].record),
      manifest: withoutManifests ? null : manifestOf(entry),
      display_hints: [],
      delisted: [],
    })),
    directory: {
      key_standings: standings ?? entries.map((entry) => b64(fixture[entry].standing)),
      hub_key_certificates: fixture.hub_key_certificates.map(b64),
    },
    rule: "newest_first" as const,
    next_cursor: null,
  };
}
