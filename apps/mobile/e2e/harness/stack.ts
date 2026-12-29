// A test hub, the web build made for it, and the server that serves it:
// with the hub's routes on the app's origin, or with the hub on its own.

import { randomBytes } from "node:crypto";
import { createServer } from "node:net";
import { join } from "node:path";
import { startHub, type TestHub, withHandlers } from "@whitespace/crypto/test-hub";
import { buildExport } from "./export";
import { buildsDir } from "./paths";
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
  /** Whether the app offers the way back by mail. */
  readonly wayBack?: boolean;
  /**
   * Whether the hub takes payments, through the provider double whose pages
   * `support/provider.ts` leads to. The app then calls the hub at its own
   * address, also with `hubOrigin` left at `same`.
   */
  readonly payments?: boolean;
}

/**
 * The seed of the root key of every hub of the suite, an obvious test value.
 * The app holds the key from its build, so with one key the hubs share the
 * exports: with a new key each, `expo export` ran for every worker of every
 * file with a hub of its own, one at a time, beside the running tests.
 */
const ROOT_SEED = Buffer.alloc(32, "whitespace browser suite").toString("base64url");

/** Below the ports that systems hand out by themselves, which start at 32768 on Linux. */
const PORTS = { from: 20_000, to: 32_000 };

/** The first of `count` ports in a row that are free now, for `chosenPort`. */
export async function freePorts(count: number): Promise<number> {
  const start = PORTS.from + (process.pid % (PORTS.to - PORTS.from));
  let free = 0;
  for (let port = start; port < PORTS.to + count; port++) {
    free = (await isFree(port)) ? free + 1 : 0;
    if (free === count) return port - count + 1;
  }
  throw new Error(`Found no ${count} free ports in a row from ${start}.`);
}

function isFree(port: number): Promise<boolean> {
  return new Promise((resolve) => {
    const server = createServer();
    server.once("error", () => resolve(false));
    server.listen(port, "127.0.0.1", () => server.close(() => resolve(true)));
  });
}

/**
 * The port of a hub that the page calls at its own address, which the build
 * holds: one for each worker that runs at a time. Global setup chose them.
 */
function chosenPort(): string {
  const { WS_E2E_HUB_PORTS: first, TEST_PARALLEL_INDEX: worker } = process.env;
  return first === undefined ? "0" : `${Number(first) + Number(worker ?? 0)}`;
}

/**
 * Starts a hub, takes the export for its root key and address, which is
 * built if no stack before had the same, and serves it. Stopping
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
  const ownAddress = options.hubOrigin === "other" || options.hubOrigin === "named";
  // The provider's pages lead back to the app, so a hub that takes payments
  // needs its origin first. The server reads the folder at each request.
  const paidDir = join(buildsDir, `payments-${randomBytes(8).toString("hex")}`);
  const early = options.payments === true ? await serveApp(paidDir, null) : null;
  const hub: TestHub = await startHub({
    env: {
      WS_TEST_HUB_ROOT_SEED: ROOT_SEED,
      ...(ownAddress && { WS_TEST_HUB_PORT: chosenPort() }),
      ...options.hubEnv,
      ...(early !== null && { WS_TEST_HUB_PAYMENTS: early.url }),
    },
    ...(options.handlers === true && withHandlers),
  }).catch(async (error) => {
    await early?.close();
    throw error;
  });
  try {
    const named = options.hubOrigin === "named";
    const other = named || early !== null || options.hubOrigin === "other";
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
      wayBack: options.wayBack === true,
      ...(early !== null && { dir: paidDir }),
    });
    const server = early ?? (await serveApp(build.dir, other ? null : hub.url));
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
    await early?.close();
    await hub.stop();
    throw error;
  }
}
