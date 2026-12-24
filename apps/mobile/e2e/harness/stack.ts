// A test hub, the web build made for it, and the server that serves it:
// with the hub's routes on the app's origin, or with the hub on its own.

import { startHub, type TestHub, withHandlers } from "@whitespace/crypto/test-hub";
import { buildExport } from "./export";
import { serveApp } from "./server";

/**
 * Where the app calls the hub: `same`, the app's own origin, where the
 * server forwards the hub's routes; `other`, the hub's own address, where
 * the browser sends preflights and reads the hub's CORS answers; `named`,
 * the hub's own port under the name `localhost`, while its storage stays at
 * `127.0.0.1`: a host other than the hub's, which the app takes for
 * somebody's own computer.
 */
export type HubOrigin = "same" | "other" | "named";

export interface Stack {
  /** The app's origin, `http://127.0.0.1:PORT`. */
  readonly url: string;
  /** Where the app sends hub requests: `url` itself, or the hub's own address. */
  readonly hubUrl: string;
  /** The hub's storage, where it has a host of its own (`named`). */
  readonly storageUrl?: string;
  /** The path of the client core chunk, for specs that delay it. */
  readonly coreChunk: string;
  /** The path of the messenger's chunk, which loads with the first look at messages. */
  readonly messengerChunk: string;
  /** The hub root key, base64url, for specs that create an account outside a page. */
  readonly hubRootKey: string;
  /** The first owner's staff id, for a hub started with `WS_STAFF_FIRST_OWNER_KEY` in `hubEnv`. */
  readonly firstOwner?: string;
  stop(): Promise<void>;
}

export interface StackOptions {
  /**
   * More environment for the hub, such as
   * `{ WS_API_RATE_LIMIT_PROFILE_WRITE: "account=1/600" }`. The test hub has
   * every rate limit off but those given here.
   */
  readonly hubEnv?: Readonly<Record<string, string>>;
  /** Where the app calls the hub. `same` unless given. */
  readonly hubOrigin?: HubOrigin;
  /** Whether the app shows the way to connect a computer of one's own. */
  readonly ownComputer?: boolean;
  /** Whether the hub delivers outbox events to the modules' handlers (`--handlers`). */
  readonly handlers?: boolean;
  /** Whether the composer offers videos and sound. */
  readonly recordings?: boolean;
  /** Whether the app offers messages. */
  readonly messages?: boolean;
  /** Whether projects can be made public and organisations followed and post. */
  readonly pages?: boolean;
  /** Whether the app offers requests to work together. */
  readonly collaborations?: boolean;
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
  const hub: TestHub = await startHub({
    env: options.hubEnv ?? {},
    ...(options.handlers === true && withHandlers),
  });
  try {
    const named = options.hubOrigin === "named";
    const other = named || options.hubOrigin === "other";
    const hubUrl = named ? hub.url.replace("127.0.0.1", "localhost") : hub.url;
    const hubRootKey = Buffer.from(hub.rootKey).toString("base64url");
    const build = await buildExport({
      rootKey: hubRootKey,
      hubUrl: other ? hubUrl : "/",
      ownComputer: options.ownComputer === true,
      recordings: options.recordings === true,
      messages: options.messages === true,
      pages: options.pages === true,
      collaborations: options.collaborations === true,
    });
    const server = await serveApp(build.dir, other ? null : hub.url);
    return {
      url: server.url,
      hubUrl: other ? hubUrl : server.url,
      ...(named && { storageUrl: hub.url }),
      coreChunk: build.coreChunk,
      messengerChunk: build.messengerChunk,
      hubRootKey,
      ...(hub.firstOwner !== null && { firstOwner: hub.firstOwner }),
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
