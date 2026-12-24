// Accounts on the test hub, and more devices of them.

import { type ApiClient, createApiClient, type FetchFunction } from "@whitespace/api-client";
import {
  createAccount,
  loadRootKey,
  MemorySecretStore,
  type RootKey,
  type SecretStore,
  type Session,
  systemClock,
  type WhitespaceCrypto,
} from "../src/index.ts";
import type { TestHub } from "./hub.ts";

export interface Account {
  readonly session: Session;
  readonly client: ApiClient;
}

export async function newAccount(
  crypto: WhitespaceCrypto,
  hub: TestHub,
  store: SecretStore = new MemorySecretStore(),
): Promise<Account> {
  const created = await createAccount(crypto, {
    baseUrl: hub.url,
    hubRootKey: hub.rootKey,
    store,
    allowCleartextSigning: true,
  });
  if (!created.ok) throw new Error(`${created.step}: ${created.error.message}`);
  return { session: created.session, client: created.client };
}

export function clientOf(hub: TestHub, session: Session, fetch?: FetchFunction): ApiClient {
  return createApiClient({
    baseUrl: hub.url,
    signer: session.signer(),
    allowCleartextSigning: true,
    ...(fetch !== undefined && { fetch }),
  });
}

/** Another device of the account, which `root` certifies. */
export async function addDevice(
  crypto: WhitespaceCrypto,
  hub: TestHub,
  { account, accountText }: Session,
  root: RootKey,
): Promise<Account> {
  const session = crypto.generateSession(account, hub.rootKey);
  const now = systemClock();
  const certificate = root.certifyDevice(account, session.deviceKey, now);
  const client = clientOf(hub, session);
  const added = await client.post("/identity/accounts/{account}/certificates", {
    path: { account: accountText },
    body: session.addDeviceBody(certificate, root.verifyingKey, now),
  });
  if (!added.ok) throw new Error(added.error.message);
  return { session, client };
}

/** A new account, and a second device of it. */
export async function withSecondDevice(crypto: WhitespaceCrypto, hub: TestHub) {
  const store = new MemorySecretStore();
  const first = await newAccount(crypto, hub, store);
  const root = await loadRootKey(crypto, store);
  if (root === null) throw new Error("no root key");
  const second = await addDevice(crypto, hub, first.session, root);
  const viewer = crypto.createViewerState(hub.rootKey);
  viewer.pinOwnRootKey(first.session.account, root.verifyingKey);
  return { first, second, viewer, root };
}
