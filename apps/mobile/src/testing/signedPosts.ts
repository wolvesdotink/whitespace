// Signed posts and the directory answers that verify them, from the fixture
// that crates/ws-ffi/tests/viewer.rs signs from test seeds. A session test
// gives them to the fake hub, as is or changed, to play a hub that tells
// the truth or one that lies.

import { fromHex, toBase64Url } from "@whitespace/crypto";
import fixture from "@whitespace/crypto/test-viewer-fixture";

const b64 = (hex: string) => toBase64Url(fromHex(hex));

/** The time the fixture was signed for, in seconds since the Unix epoch. */
export const SIGNED_AT = fixture.now;
/** The hub root key the fixture's answers are signed under. */
export const HUB_ROOT_KEY = fromHex(fixture.hub_root_key);
/** The account that wrote the fixture's post. */
export const AUTHOR = fixture.account;
/** The hub's statement of the author's root key, as the directory serves it. */
export const ROOT_KEY_STATEMENT = b64(fixture.root_key_statement);
/** The text of the fixture's post. */
export const TEXT = "Hello from the fixture.";

/** The post envelope, with the account it claims replaced by `account` if given. */
function envelope(account?: string): string {
  const bytes = fromHex(fixture.active.post);
  // The account field follows the 42 bytes of the envelope header and the
  // version byte (posts protocol section 7).
  if (account !== undefined) bytes.set(fromHex(account), 43);
  return toBase64Url(bytes);
}

/**
 * A page with the fixture's post, as `GET /posts/feed` or
 * `GET /posts/by-account/{account}` serves it. `claim` makes the envelope
 * name another author; `standings` replaces the key standings.
 */
export function signedPage({ claim, standings }: { claim?: string; standings?: string[] } = {}) {
  return {
    posts: [
      {
        post: envelope(claim),
        post_id: fixture.active.post_id,
        publication: b64(fixture.active.record),
      },
    ],
    directory: {
      key_standings: standings ?? [b64(fixture.active.standing)],
      hub_key_certificates: fixture.hub_key_certificates.map(b64),
    },
    rule: "newest_first" as const,
    next_cursor: null,
  };
}
