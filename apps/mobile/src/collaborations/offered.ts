/**
 * Whether the app offers requests to work together, their terms and the form
 * that reports them. Off until the owner of the platform decides to open them
 * (docs/decisions/0011-collaborations.md). A build turns it on with
 * `EXPO_PUBLIC_COLLABORATIONS=on`.
 */
export const COLLABORATIONS_OFFERED = process.env.EXPO_PUBLIC_COLLABORATIONS === "on";
