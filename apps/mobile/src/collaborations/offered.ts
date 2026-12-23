/**
 * Whether the app offers requests to work together and their terms. Off until
 * the hub lets people ask each other (docs/decisions/0011-collaborations.md,
 * step 3): until then every list is empty. A build turns it on with
 * `EXPO_PUBLIC_COLLABORATIONS=on`.
 */
export const COLLABORATIONS_OFFERED = process.env.EXPO_PUBLIC_COLLABORATIONS === "on";
