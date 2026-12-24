/**
 * Whether the app offers requests to work together and their terms. Off until
 * people can report a request (docs/decisions/0011-collaborations.md, step 2):
 * until then the hub lets nobody be asked, and every list is empty. A build turns it on with
 * `EXPO_PUBLIC_COLLABORATIONS=on`.
 */
export const COLLABORATIONS_OFFERED = process.env.EXPO_PUBLIC_COLLABORATIONS === "on";
