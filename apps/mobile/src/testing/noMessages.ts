// The messages of a device without a conversation. A test spreads them and
// states what it needs.

import type { AccountApi } from "../session/controller";

/** A device that has no root key. It takes any phrase and opens none with it. */
export const noRootKey: AccountApi["withRootKey"] = async (_phrase, use) => ({
  ok: true,
  value: await use(null),
});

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
  missing: () => [],
  before: () => [],
  together: (id) => [id],
  moved: () => false,
  question: () => null,
  cameBack: () => null,
  asksAbout: () => [],
  isInside: () => false,
  isThem: async () => {},
  goOn: async () => {},
  startGroup: async () => ({ ok: false, error: "not_reachable", accounts: [] }),
  openThread: async () => ({ ok: false, error: "not_reachable", accounts: [] }),
  replace: async () => ({ ok: false, error: "over", accounts: [] }),
  invite: async () => ({ ok: false, error: "over", accounts: [] }),
  expel: async () => ({ ok: false, error: "over", accounts: [] }),
  rename: async () => false,
  lines: async () => [],
  reported: () => null,
  backup: {
    state: { on: false, gone: false, answered: false, writtenAt: null },
    decline: async () => {},
    start: async () => "needs_key",
    run: async () => null,
    delete: async () => null,
    list: async () => ({ ok: true, backups: [] }),
    restore: async () => ({ ok: true, backups: [] }),
  },
};
