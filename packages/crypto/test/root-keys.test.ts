// What `pinAccounts` says when lists of root keys do not come as asked for.

import { createApiClient } from "@whitespace/api-client";
import { loadCrypto, pinAccounts } from "../src/index.ts";
import { loadFixture } from "./helpers.ts";
import { problem } from "./world.ts";

const f = loadFixture();
/** Two lists, the second with two accounts. */
const ACCOUNTS = Array.from({ length: 34 }, (_, at) => at.toString(16).padStart(32, "0"));
const NOBODY = () => Response.json({ root_keys: [] });

/** Asks a hub that gives `answers` one after the other. */
async function ask(answers: readonly (() => Response)[], signal?: AbortSignal) {
  const crypto = await loadCrypto();
  const viewer = crypto.createViewerState(f.hubRootKey, () => f.now);
  let asked = 0;
  const client = createApiClient({
    baseUrl: "https://hub.test",
    fetch: async () => answers[asked++]?.() ?? problem(500, "internal"),
  });
  const error = await pinAccounts(client, viewer, ACCOUNTS, signal);
  viewer.dispose();
  return { error, asked };
}

test.each([
  ["fails", () => problem(500, "internal"), { status: 500 }],
  ["is no list", () => Response.json(null), { kind: "response" }],
])(
  "a list that %s is the reason, and not an account that the other leaves out",
  async (_, second, reason) => {
    const { error } = await ask([NOBODY, second]);
    expect(error).toMatchObject(reason);
  },
);

test("accounts that do not exist are the reason where every list came", async () => {
  const { error } = await ask([NOBODY, NOBODY]);
  expect(error).toMatchObject({ kind: "problem", status: 404 });
});

test("an abort ends the asking, also for a list the hub was too busy for", async () => {
  const leaves = new AbortController();
  const second = () => {
    leaves.abort();
    throw leaves.signal.reason;
  };
  const { error, asked } = await ask([() => problem(503, "busy"), second], leaves.signal);
  expect(error).toMatchObject({ kind: "network", aborted: true });
  expect(asked).toBe(2);
});
