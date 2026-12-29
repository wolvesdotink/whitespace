// The error codes of crates/ws-ffi and the one error class that carries them.

/**
 * Every code the client core can fail with, in the order of
 * `crates/ws-ffi/src/error.rs`. A test checks this list against the module.
 */
export const errorCodes = [
  "malformed",
  "over_limit",
  "unknown_version",
  "unknown_critical_extension",
  "unsupported_algorithm",
  "unknown_media_type",
  "wrong_structure_type",
  "wrong_signer",
  "bad_signature",
  "not_yet_valid",
  "expired",
  "wrong_provider",
  "manifest_mismatch",
  "unknown_source",
  "expiring_manifest",
  "media_mismatch",
  "lasting_manifest",
  "publication_mismatch",
  "lease_mismatch",
  "cursor_mismatch",
  "size_mismatch",
  "hash_mismatch",
  "wrong_account",
  "wrong_audience",
  "revocation_mismatch",
  "root_key_changed",
  "root_key_replaced",
  "root_key_recovered",
  "broken_chain",
  "role_conflict",
  "opener_mismatch",
  "clock_went_back",
  "missing_signature",
  "replayed",
  "terms_mismatch",
  "signing_failed",
  "unsupported_block",
  "unused_media",
  "invalid_characters",
  "not_normalized",
  "invalid_format",
  "cluster_too_long",
  "too_long",
  "missing_partnership_label",
  "aspect_mismatch",
  "out_of_range",
  "media_type_not_supported",
  "invalid_input",
  "wrong_key_kind",
  "wrong_hub",
  "signed_out",
  "state_corrupt",
  "randomness",
  "unexpected",
] as const;

/** One code out of the closed set. See `crates/ws-ffi/src/error.rs` for each. */
export type ErrorCode = (typeof errorCodes)[number];

const known: ReadonlySet<string> = new Set(errorCodes);

export function isErrorCode(value: unknown): value is ErrorCode {
  return typeof value === "string" && known.has(value);
}

/**
 * A failed call into the client core. The message is the code and nothing
 * else, and the error has no `cause`, so logging it shows no input.
 */
export class CryptoError extends Error {
  readonly code: ErrorCode;

  constructor(code: ErrorCode) {
    super(code);
    this.code = code;
  }

  override get name(): string {
    return "CryptoError";
  }
}

/** Runs a call into the module and turns what it throws into a `CryptoError`. */
export function call<T>(run: () => T): T {
  try {
    return run();
  } catch (error: unknown) {
    // The module throws an Error whose message is the code. Anything else
    // is a bug, and its message is dropped because it could quote input.
    const code =
      error instanceof Error && isErrorCode(error.message) ? error.message : "unexpected";
    throw new CryptoError(code);
  }
}
