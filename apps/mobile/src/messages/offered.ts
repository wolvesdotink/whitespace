/**
 * Whether the app offers messages. Off until a person can report a message
 * (docs/protocol/messaging.md, section 19, step 12) and the owner opens it. A
 * build turns it on with `EXPO_PUBLIC_MESSAGES=on`, as the browser suite does.
 */
export const MESSAGES_OFFERED = process.env.EXPO_PUBLIC_MESSAGES === "on";
