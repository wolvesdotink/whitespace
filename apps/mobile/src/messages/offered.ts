/**
 * Whether the app offers messages. Off until the owner opens them
 * (docs/protocol/messaging.md, section 19, step 12). A
 * build turns it on with `EXPO_PUBLIC_MESSAGES=on`, as the browser suite does.
 */
export const MESSAGES_OFFERED = process.env.EXPO_PUBLIC_MESSAGES === "on";
