import type { Messages } from "@whitespace/crypto";

/** The part of `Messages` for groups, for a test that has none. */
export const NO_GROUPS: Pick<Messages, "members" | "startGroup" | "invite" | "expel" | "rename"> = {
  members: () => [],
  startGroup: async () => ({ ok: false, error: "not_reachable", accounts: [] }),
  invite: async () => ({ ok: false, error: "over", accounts: [] }),
  expel: async () => ({ ok: false, error: "over", accounts: [] }),
  rename: async () => false,
};
