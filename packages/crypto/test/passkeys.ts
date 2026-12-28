// A password manager in memory, for tests that sign up or in without a
// browser's sheet. No build of the app may hold it: whoever reads its
// memory has every secret (apps/mobile/src/__tests__/no-test-code.test.ts).

import { markNew } from "../src/newSecret.ts";
import {
  type NewPasskey,
  type PasskeyFailure,
  type Passkeys,
  passkeyQuestion,
} from "../src/passkey.ts";

type Kept = {
  readonly id: Uint8Array;
  readonly account: Uint8Array;
  readonly secret: Uint8Array;
};

/** How the manager behaves, which a test may change between two calls. */
export type MemoryPasskeys = Passkeys & {
  /** Answers every call with this, as when the person closes the sheet. */
  refuses: PasskeyFailure["reason"] | null;
  /** Leaves the question open, as Android's bar for a phone without a passkey, until the app closes it. */
  waits: boolean;
  /** Whether the secret comes with the creation, or only once the passkey is used. */
  secretAtCreation: boolean;
  /** Whether it has the PRF at all. */
  hasPrf: boolean;
  /** Loses every passkey, as with a lost account at the provider. */
  loseAll(): void;
};

/** An empty one. Asked for any passkey, it takes the one made last. */
export function memoryPasskeys(): MemoryPasskeys {
  let kept: readonly Kept[] = [];
  const { question, asking } = passkeyQuestion(() => {});
  const unanswered = () => asking(() => new Promise<never>(() => {}));
  const random = () => crypto.getRandomValues(new Uint8Array(32));
  const among = (ids: readonly Uint8Array[]) => {
    const names = new Set(ids.map(String));
    return kept.filter(({ id }) => names.has(String(id)));
  };
  return {
    question,
    refuses: null,
    waits: false,
    secretAtCreation: true,
    hasPrf: true,
    loseAll() {
      kept = [];
    },
    async create({ account, existing }: NewPasskey) {
      if (this.waits) return unanswered();
      if (this.refuses !== null) return { ok: false, reason: this.refuses };
      if (among(existing).length > 0) return { ok: false, reason: "already_there" };
      const made = { id: random(), account: account.slice(), secret: random() };
      // As a real one, it overwrites the passkey of the same account.
      kept = [...kept.filter((other) => String(other.account) !== String(account)), made];
      const secret = this.hasPrf && this.secretAtCreation ? markNew(made.secret.slice()) : null;
      return { ok: true, id: made.id.slice(), secret };
    },
    async open(ids) {
      if (this.waits) return unanswered();
      if (this.refuses !== null) return { ok: false, reason: this.refuses };
      const found = (ids === undefined ? kept : among(ids)).at(-1);
      if (found === undefined) return { ok: false, reason: "dismissed" };
      if (!this.hasPrf) return { ok: false, reason: "no_secret" };
      const { id, account, secret } = found;
      return { ok: true, id: id.slice(), account: account.slice(), secret: secret.slice() };
    },
  };
}
