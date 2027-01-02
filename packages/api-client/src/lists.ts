/**
 * The most accounts one request can name, for the routes that take a list of
 * them in the query (`MAX_LISTED_ACCOUNTS` in crates/ws-core).
 */
export const MAX_LISTED_ACCOUNTS = 32;

/** `accounts` in lists that one request each can name. */
export function accountLists(accounts: readonly string[]): string[][] {
  const lists: string[][] = [];
  for (let at = 0; at < accounts.length; at += MAX_LISTED_ACCOUNTS) {
    lists.push(accounts.slice(at, at + MAX_LISTED_ACCOUNTS));
  }
  return lists;
}
