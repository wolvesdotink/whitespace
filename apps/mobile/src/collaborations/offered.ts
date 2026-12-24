/**
 * Whether the app offers requests to work together, their terms and the form
 * that reports them. Off until step 2 of docs/decisions/0011-collaborations.md
 * is complete: until then the hub lets nobody be asked, and every list is
 * empty. A build turns it on with `EXPO_PUBLIC_COLLABORATIONS=on`.
 */
export const COLLABORATIONS_OFFERED = process.env.EXPO_PUBLIC_COLLABORATIONS === "on";
