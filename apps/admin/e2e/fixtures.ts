// The browser suite's fixtures of apps/mobile/e2e, with a stack of the
// admin app's own: a test hub whose first owner is a staff key this
// process made, the admin app's export for that hub, and a server that
// serves it on its own origin. The page reaches the hub on the hub's
// origin, as a deployment does, and the gate lets through only the two.

import { execFile } from "node:child_process";
import { randomBytes } from "node:crypto";
import { readdirSync, readFileSync, rmSync } from "node:fs";
import { join } from "node:path";
import { promisify } from "node:util";
import {
  createAccount,
  loadCrypto,
  MemorySecretStore,
  StaffClient,
  type WhitespaceCrypto,
} from "@whitespace/crypto";
import { imageAuthor, type Picture } from "@whitespace/crypto/test-author";
import { startHub } from "@whitespace/crypto/test-hub";
import { test as base } from "../../mobile/e2e/fixtures";
import { serveApp } from "../../mobile/e2e/harness/server";
import type { Stack } from "../../mobile/e2e/harness/stack";
import { writePolicy } from "../scripts/policy";

const appDir = join(__dirname, "..");

export interface Admin {
  /** The first owner, signing in the test's process as an owner's own device would. */
  readonly owner: StaffClient;
  /** The first owner's staff id. */
  readonly ownerId: string;
  /** The admin app's origin and the hub's, for the harness of apps/mobile/e2e. */
  readonly stack: Stack;
  /**
   * A new account publishes a post of `text` and `pictures`, and another
   * reports it with the ground illegal, through the hub's routes. Answers
   * the case it opened, and how its author complains once it is decided,
   * which answers the complaint's id.
   */
  report(
    text: string,
    notice: Notice,
    pictures?: readonly Picture[],
  ): Promise<{
    readonly caseId: string;
    readonly author: string;
    readonly postId: string;
    complain(explanation: string): Promise<string>;
  }>;
}

/** What an illegal report says, besides its category. */
export interface Notice {
  readonly explanation: string;
  readonly name: string;
  readonly email: string;
}

/** An account of its own at the hub, signing in this process. */
async function account(crypto: WhitespaceCrypto, hub: { url: string; rootKey: Uint8Array }) {
  const made = await createAccount(crypto, {
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    store: new MemorySecretStore(),
    allowCleartextSigning: true,
  });
  if (!made.ok) throw new Error(`${made.step}: ${made.error.message}`);
  return made;
}

/** Exports the admin app for the hub at `hubUrl` and fills in its policy. */
async function buildExport(hubUrl: string, rootKey: string): Promise<string> {
  const dir = join(__dirname, "output", "build");
  rmSync(dir, { recursive: true, force: true });
  await promisify(execFile)(
    join(appDir, "node_modules", ".bin", "expo"),
    ["export", "--platform", "web", "--output-dir", dir],
    {
      cwd: appDir,
      env: {
        ...process.env,
        EXPO_PUBLIC_HUB_URL: hubUrl,
        EXPO_PUBLIC_HUB_ROOT_KEY: rootKey,
        EXPO_NO_TELEMETRY: "1",
        CI: "1",
      },
    },
  );
  const scripts = join(dir, "_expo", "static", "js", "web");
  const texts = readdirSync(scripts).map((name) => readFileSync(join(scripts, name), "utf8"));
  if (!texts.some((text) => text.includes(rootKey))) {
    throw new Error(`The export in ${dir} lacks the hub's root key: Metro used a stale cache.`);
  }
  writePolicy(dir, hubUrl);
  return dir;
}

export const test = base.extend<object, { admin: Admin }>({
  admin: [
    // biome-ignore lint/correctness/noEmptyPattern: Playwright reads what a fixture needs from this pattern.
    async ({}, use) => {
      const crypto = await loadCrypto();
      const ownerKey = crypto.generateStaffKey();
      const hub = await startHub({ env: { WS_STAFF_FIRST_OWNER_KEY: ownerKey.verifyingKeyText } });
      try {
        const ownerId = hub.firstOwner;
        if (ownerId === null) throw new Error("The test hub enrolled no first owner.");
        const rootKey = Buffer.from(hub.rootKey).toString("base64url");
        const server = await serveApp(await buildExport(hub.url, rootKey), null);
        try {
          const signer = ownerKey.staffSigner({ hubRootKey: hub.rootKey, staffId: ownerId });
          const owner = new StaffClient({ baseUrl: hub.url, signer, allowCleartextSigning: true });
          const stack: Stack = {
            url: server.url,
            hubUrl: hub.url,
            hubRootKey: rootKey,
            coreChunk: "",
            stop: async () => {},
          };
          const report: Admin["report"] = async (text, notice, pictures = []) => {
            const handle = `author${randomBytes(4).toString("hex")}`;
            const author = await imageAuthor(crypto, hub, { handle, name: "Case author" });
            const published = await author.publish(text, pictures);
            if (published.kind !== "published") throw new Error(`publish: ${published.kind}`);
            const post = { postIdText: published.postId };
            const reporter = await account(crypto, hub);
            const sent = await reporter.client.post("/moderation/reports", {
              body: {
                post_id: post.postIdText,
                category: "other",
                ground: "illegal",
                good_faith: true,
                ...notice,
              },
            });
            if (!sent.ok) throw new Error(sent.error.message);
            const queue = await owner.cases();
            if (!queue.ok) throw new Error(queue.error.message);
            const opened = queue.data.cases.find(
              (entry) => entry.content.post_id === post.postIdText,
            );
            if (opened === undefined) throw new Error("The report opened no case.");
            const caseId = opened.case_id;
            const complain = async (explanation: string) => {
              const lodged = await author.client.post("/moderation/complaints", {
                body: { case_id: caseId, explanation },
              });
              if (!lodged.ok) throw new Error(lodged.error.message);
              return lodged.data.complaint_id;
            };
            return { caseId, author: author.account, postId: post.postIdText, complain };
          };
          await use({ owner, ownerId, stack, report });
        } finally {
          await server.close();
        }
      } finally {
        await hub.stop();
      }
    },
    { scope: "worker", timeout: 300_000 },
  ],
  stack: [async ({ admin }, use) => use(admin.stack), { scope: "worker" }],
});

export { expect } from "../../mobile/e2e/fixtures";
