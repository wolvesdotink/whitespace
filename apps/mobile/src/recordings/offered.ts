/**
 * Whether the composer offers videos and sound. Off until moderators can see
 * a reported video in the admin app. A build turns it on with
 * `EXPO_PUBLIC_RECORDINGS=on`, as the browser suite does.
 */
export const RECORDINGS_OFFERED = process.env.EXPO_PUBLIC_RECORDINGS === "on";
