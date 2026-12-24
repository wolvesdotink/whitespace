import type { Href } from "expo-router";

/** The account's conversations. */
export const MESSAGES_PATH = "/your-messages";

/** The page that starts a group. */
export const NEW_GROUP_PATH = "/new-group";

/** What the people of a group wrote. */
export function groupHref(group: string): Href {
  return { pathname: "/group/[group]", params: { group } };
}

/** Who is in a group. */
export function groupMembersHref(group: string): Href {
  return { pathname: "/group-members/[group]", params: { group } };
}

/** The backup of the messages of this device. */
export const MESSAGE_BACKUP_PATH = "/message-backup";

/** What the account and `account` wrote to each other. */
export function conversationHref(account: string): Href {
  return { pathname: "/conversation/[account]", params: { account } };
}

/** The form that reports messages of `place`, the account of a person or the id of a group. */
export function reportMessagesHref(place: string): Href {
  return { pathname: "/report/messages/[place]", params: { place } };
}
