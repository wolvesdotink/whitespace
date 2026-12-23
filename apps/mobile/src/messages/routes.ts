import type { Href } from "expo-router";

/** The account's conversations. */
export const MESSAGES_PATH = "/your-messages";

/** What the account and `account` wrote to each other. */
export function conversationHref(account: string): Href {
  return { pathname: "/conversation/[account]", params: { account } };
}
