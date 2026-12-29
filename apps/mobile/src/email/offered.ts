import type { EmailState } from "./email";

/**
 * Whether an email address opens a way back into the account. Off until the
 * hub, the page that stops an attempt and the screens for it are there (steps
 * 11 and 12 of docs/decisions/0016-sign-in.md). While it is off, the root key
 * signs every new address for notices only, and no text promises more. A build
 * turns it on with `EXPO_PUBLIC_WAY_BACK=on`, as the browser suite does.
 *
 * These are missing before it goes on:
 * - the question in conversations about somebody who came back;
 * - the way in only where the hub keeps addresses: "I cannot get in" also stands
 *   on the sign-in page of a hub that keeps none;
 * - the sentences on it in the documents, such as the legal texts.
 */
export const WAY_BACK_OFFERED: boolean = process.env.EXPO_PUBLIC_WAY_BACK === "on";

/** Whether the account can come back by its address, so that a single passkey is not all there is. */
export const countsAsWayIn = (state: EmailState | null): boolean =>
  WAY_BACK_OFFERED && state?.address?.use === "way-back";
