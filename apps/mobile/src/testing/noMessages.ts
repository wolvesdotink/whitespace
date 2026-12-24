// The `Messages` of a device without a conversation. A test spreads it and
// states what it needs.

import type { AccountApi } from "../session/controller";

export const noMessages: Awaited<ReturnType<AccountApi["openMessages"]>> = {
  conversations: [],
  sync: async () => null,
  seen: async () => {},
  start: async () => ({ ok: false, error: "not_reachable" }),
  send: async () => null,
  sendPhoto: async () => null,
  uploadPhotos: async () => [],
  openPhoto: async () => ({ ok: false, reason: "not_served", attempts: [] }),
  end: async () => {},
  members: () => [],
  startGroup: async () => ({ ok: false, error: "not_reachable", accounts: [] }),
  invite: async () => ({ ok: false, error: "over", accounts: [] }),
  expel: async () => ({ ok: false, error: "over", accounts: [] }),
  rename: async () => false,
  lines: async () => [],
  reported: () => null,
};
