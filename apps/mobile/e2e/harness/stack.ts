// A test hub, the web build made for it, and the server that serves both on
// one origin.

import { startHub, type TestHub } from "@whitespace/crypto/test-hub";
import { buildExport } from "./export";
import { serveApp } from "./server";

export interface Stack {
  /** The app's origin, `http://127.0.0.1:PORT`. The hub's routes are on it too. */
  readonly url: string;
  /** The path of the client core chunk, for specs that delay it. */
  readonly coreChunk: string;
  stop(): Promise<void>;
}

export interface StackOptions {
  /**
   * More environment for the hub, such as
   * `{ WS_API_RATE_LIMIT_PROFILE_WRITE: "account=1/600" }`. The test hub has
   * every rate limit off but those given here.
   */
  readonly hubEnv?: Readonly<Record<string, string>>;
}

/**
 * Starts a hub, builds the export for its root key and serves it. Stopping
 * closes the server, then stops the hub and drops its database. If a step
 * fails, what already started stops before the error is thrown.
 */
export async function startStack(options: StackOptions = {}): Promise<Stack> {
  const { DATABASE_URL } = process.env;
  if (DATABASE_URL === undefined) {
    throw new Error(
      "The browser tests need DATABASE_URL naming a Postgres server where the test hub may " +
        "create a database. Start the one in compose.yaml and export DATABASE_URL as the root " +
        "README says under Build and test.",
    );
  }
  const hub: TestHub = await startHub({ env: options.hubEnv ?? {} });
  try {
    const build = await buildExport(Buffer.from(hub.rootKey).toString("base64url"));
    const server = await serveApp(build.dir, hub.url);
    return {
      url: server.url,
      coreChunk: build.coreChunk,
      stop: async () => {
        try {
          await server.close();
        } finally {
          await hub.stop();
        }
      },
    };
  } catch (error) {
    await hub.stop();
    throw error;
  }
}
