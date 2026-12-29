// The terms of a collaboration over the hub's API
// (crates/modules/collaborations/README.md), as section 8 of the
// collaborations protocol lets a side trust them: the words come from the
// exact bytes, and a signature counts only once it verified.

import type { ApiClient, ApiError, components } from "@whitespace/api-client";
import { fromBase64, fromHex, toBase64Url } from "./bytes.ts";
import {
  type CollaborationTerms,
  type Session,
  type TermsSide,
  type UnixSeconds,
  unixSeconds,
  type ViewerState,
  type WhitespaceCrypto,
} from "./core.ts";
import { addCertificates, checkWithPins, pinAccounts, readableStandings } from "./directory.ts";

type Served = components["schemas"]["CollaborationVersion"];

/**
 * How the signature of a side stands. `failed`: the hub names one that does
 * not verify, or that somebody else made. `gone`: the hub deleted the account
 * of whoever signed, and with it the answers that could verify it.
 */
export type TermsSignatureState = "missing" | "verified" | "failed" | "gone";

/** One version of the terms. All but `terms` and `signatures` is the hub's word. */
export interface TermsVersion {
  readonly number: number;
  readonly writtenBy: TermsSide;
  readonly writtenAt: number;
  /** What the writer said about it. Nobody signs it. */
  readonly note: string;
  /**
   * What the bytes say. `null` if they do not parse, or are no terms of this
   * request, this number and these two sides.
   */
  readonly terms: CollaborationTerms | null;
  /** The exact bytes of `terms`, which a signature covers. */
  readonly bytes: Uint8Array;
  readonly signatures: Readonly<Record<TermsSide, TermsSignatureState>>;
  /** The account of whoever signed for each side, hex. For a person it is the side's own. */
  readonly signers: Readonly<Record<TermsSide, string | null>>;
  /**
   * For a side whose signature verified, the date of its signer's way back by
   * mail as `VerifiedTermsSignature` has it, also for one from before: only the
   * hub says when it received a signature. Show it with the signature.
   */
  readonly cameBackAt: Readonly<Record<TermsSide, UnixSeconds | null>>;
}

/** Where the terms of a request stand, for one of its sides. */
export interface TermsRead {
  /** The side that reads. */
  readonly side: TermsSide;
  /** The newest version, the one before it and the one the hub says holds, newest first. */
  readonly versions: readonly TermsVersion[];
  /**
   * The highest number that both signed: the signature of the reader's own side
   * verified, and that of the other side did too or its signer's account is
   * deleted.
   */
  readonly holds: number | null;
  /** The project the two have, by the hub's word, hex. */
  readonly project: string | null;
  /**
   * Whether a moderator removed the request: nobody writes or signs any more,
   * and `versions` holds only what both signed.
   */
  readonly removed: boolean;
  /**
   * Which sides are organisations, for each of which somebody else signs. Of
   * the other side it is the hub's word: show the name of who signed for it.
   */
  readonly organisations: Readonly<Record<TermsSide, boolean>>;
}

/**
 * Whether both signed, as far as the device of `side` can tell. The hub's word
 * is enough for a deleted account of the other side, or the deletion would take
 * the terms from the side that stays. It is never enough for the reader's own
 * side, or the hub could bind them to terms that only the other side signed.
 */
function isAgreed({ signatures }: TermsVersion, side: TermsSide): boolean {
  const other = signatures[side === "first" ? "second" : "first"];
  return signatures[side] === "verified" && (other === "verified" || other === "gone");
}

/**
 * Reads the terms of the accepted `request` (hex) for one of its sides,
 * `account` (hex), or the `organisation` it acts for, and verifies the
 * signatures with `viewer`. The signature of a person must be by that person,
 * and that of an organisation by anybody but it. An answer that is missing,
 * of the hub or of its directory, fails the whole read, so a signature is
 * never called false for want of a key.
 */
export async function readTermsOf(options: {
  readonly client: ApiClient;
  readonly crypto: WhitespaceCrypto;
  readonly viewer: ViewerState;
  readonly account: string;
  readonly organisation?: string;
  readonly request: string;
}): Promise<
  { readonly ok: true; readonly read: TermsRead } | { readonly ok: false; readonly error: ApiError }
> {
  const { client, crypto, viewer, account, organisation, request } = options;
  const answer = await client.get("/collaborations/requests/{id}/terms", {
    path: { id: request },
    query: actingFor(organisation),
  });
  if (!answer.ok) return answer;
  const { side, project, removed, versions } = answer.data;
  // Of its own side the device knows what it is, whatever the hub says.
  const isOrganisation = (of: TermsSide) =>
    of === side ? organisation !== undefined : answer.data.organisations.includes(of);
  const organisations = { first: isOrganisation("first"), second: isOrganisation("second") };

  // The newest version first: the others are between the same two, or not shown.
  let sides: CollaborationTerms["accounts"] | null = null;
  const readable: { served: Served; bytes: Uint8Array; terms: CollaborationTerms | null }[] = [];
  for (const served of versions) {
    const bytes = bytesOf(served.terms);
    const terms = termsIn(crypto, bytes);
    const isOurs =
      terms?.requestText === request &&
      terms.number === served.number &&
      terms.accounts[side] === (organisation ?? account) &&
      (sides ?? terms.accounts).first === terms.accounts.first &&
      (sides ?? terms.accounts).second === terms.accounts.second;
    if (isOurs) sides = terms.accounts;
    readable.push({ served, bytes, terms: isOurs ? terms : null });
  }

  const signers = new Set(versions.flatMap((v) => v.signatures.map((s) => s.account)));
  const standings = new Map<string, Uint8Array[]>();
  if (signers.size > 0) {
    const keys = await client.get("/directory/hub-keys");
    if (!keys.ok) return keys;
    addCertificates(viewer, keys.data.certificates);
  }
  for (const signer of signers) {
    // Past the HTTP cache: it can hold an answer from before the device signed in.
    const read = await client.get("/directory/accounts/{account}/key-standings", {
      path: { account: signer },
      cache: "reload",
    });
    if (read.ok) standings.set(signer, readableStandings(read.data.answers));
    else if (read.error.kind !== "problem" || !read.error.is("unknown_account")) return read;
  }
  const unread = await pinAccounts(client, viewer, standings.keys(), undefined);
  if (unread !== null) return { ok: false, error: unread };

  const checked = await checkWithPins(client, viewer, undefined, (failed) =>
    readable.map(({ served, bytes, terms }): TermsVersion => {
      const signerOf = (of: TermsSide) =>
        served.signatures.find((one) => one.side === of)?.account ?? null;
      const cameBackAt: Record<TermsSide, UnixSeconds | null> = { first: null, second: null };
      const stateOf = (of: TermsSide): TermsSignatureState => {
        const given = served.signatures.find((one) => one.side === of);
        if (given === undefined) return "missing";
        const known = standings.get(given.account);
        // The rule of protocol section 8 on who signs for a side also holds for
        // a deleted account. The reader's own is not deleted, whatever the hub says.
        if (known === undefined)
          return terms !== null &&
            given.account !== account &&
            (given.account === terms.accounts[of]) !== organisations[of]
            ? "gone"
            : "failed";
        try {
          const input = {
            signature: fromBase64(given.signature),
            standings: known,
            account: fromHex(given.account),
            terms: bytes,
            side: of,
            receivedAt: unixSeconds(given.received_at),
          };
          const verified = viewer.verifyTerms(input, "shown");
          if (verified.forItself === organisations[of] || terms === null) return "failed";
          cameBackAt[of] = verified.cameBackAt;
          return "verified";
        } catch (error: unknown) {
          failed(given.account, error);
          return "failed";
        }
      };
      return {
        number: served.number,
        writtenBy: served.written_by,
        writtenAt: served.written_at,
        note: served.note,
        terms,
        bytes,
        signatures: { first: stateOf("first"), second: stateOf("second") },
        signers: { first: signerOf("first"), second: signerOf("second") },
        cameBackAt,
      };
    }),
  );
  const agreed = checked.filter((version) => isAgreed(version, side)).map(({ number }) => number);
  return {
    ok: true,
    read: {
      side,
      versions: checked,
      holds: agreed.length === 0 ? null : Math.max(...agreed),
      project: project ?? null,
      removed: removed === true,
      organisations,
    },
  };
}

/**
 * Signs `version` for `side`, as `readTermsOf` read it for the screen on which
 * the person agreed, and sends the signature, for the `organisation` that is
 * the side if there is one. The hub refuses it with
 * `terms_changed` once there is a newer version, and takes a second one for
 * the same version as the first. Throws for a version without `terms`, which
 * nobody saw, and with the codes of collaborations protocol section 6 for
 * terms that nobody may sign.
 */
export async function signTermsOf(options: {
  readonly client: ApiClient;
  readonly session: Session;
  readonly organisation?: string;
  readonly request: string;
  readonly side: TermsSide;
  readonly version: TermsVersion;
  readonly signedAt: UnixSeconds;
}): Promise<{ readonly ok: true } | { readonly ok: false; readonly error: ApiError }> {
  const { client, session, organisation, request, side, version, signedAt } = options;
  if (version.terms === null) throw new TypeError("nobody can read these terms");
  const signature = toBase64Url(session.signTerms(version.bytes, side, { signedAt }));
  const answer = await client.post("/collaborations/requests/{id}/signatures", {
    path: { id: request },
    query: actingFor(organisation),
    body: { number: version.number, signature },
  });
  return answer.ok ? { ok: true } : answer;
}

const actingFor = (organisation: string | undefined) =>
  organisation === undefined ? {} : { organisation };

/** The bytes of a version. Text that is no base64url gives none, which no version is. */
function bytesOf(terms: Served["terms"]): Uint8Array {
  try {
    return fromBase64(terms);
  } catch {
    return new Uint8Array();
  }
}

function termsIn(crypto: WhitespaceCrypto, bytes: Uint8Array): CollaborationTerms | null {
  try {
    return crypto.readTerms(bytes);
  } catch {
    return null;
  }
}
