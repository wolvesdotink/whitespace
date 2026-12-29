import type { EmailState } from "./email";

/**
 * Whether an email address opens a way back into the account. Off until the
 * hub, the page that stops an attempt and the screens for it are there (steps
 * 11 and 12 of docs/decisions/0016-sign-in.md). While it is off, the root key
 * signs every new address for notices only, and no text promises more. A build
 * turns it on with `EXPO_PUBLIC_WAY_BACK=on`, as the browser suite does.
 *
 * These are missing before it goes on:
 * - the switch for the way back, which goes off only once a passkey or key file
 *   has opened its copy of the root key;
 * - the question to somebody who gave an address before, asked once;
 * - texts that go by what the address is for: `email.wayBack` also stands beside
 *   one for notices alone, `email.askRemove` does not say that the way back goes
 *   too, "Confirm the address" after a new key signs for notices alone, and the
 *   page `/key-off-phone` says that nobody can bring the account back;
 * - the last passkey in exchange for such an address. Then the device takes the
 *   root key back into its record, and `signOpeners` no longer refuses with
 *   `opener_ends`.
 */
export const WAY_BACK_OFFERED: boolean = process.env.EXPO_PUBLIC_WAY_BACK === "on";

/** Whether the account can come back by its address, so that a single passkey is not all there is. */
export const countsAsWayIn = (state: EmailState | null): boolean =>
  WAY_BACK_OFFERED && state?.address?.use === "way-back";
