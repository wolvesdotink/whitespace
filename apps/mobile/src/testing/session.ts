// Builds session environments for tests: the real client core, a store in
// memory and a hub of the test's choice.

import type { FetchFunction } from "@whitespace/api-client";
import * as core from "@whitespace/crypto";
import { storedDismissed } from "../devices/devices";
import { storedTakeover } from "../devices/takeover";
import { storedAddress } from "../email/known";
import { storedFeedSeen } from "../feed/rules";
import { storedPayment } from "../money/api";
import { storedSeen } from "../notifications/seen";
import { storedKnown } from "../passkeys/known";
import { storedWish } from "../passkeys/wish";
import { storedPushChoice } from "../push/push";
import { SessionController, type SessionState } from "../session/controller";
import type { DeviceValue } from "../session/deviceValue";
import type { SessionChannel, SessionEnvironment } from "../session/environment-types";
import { memoryProgress } from "../session/progress";
import { type Kept, storedWords } from "../state/keptWords";
import { storedNodes } from "../state/nodeChoices";
import { storedQuality } from "../state/quality";
import { storedOpened } from "../stories/opened";
import { memoryStorage } from "./memoryStorage";

type Environment = Extract<SessionEnvironment, { kind: "available" }>;

export type TestDevice = Pick<
  Environment,
  | "store"
  | "messages"
  | "archive"
  | "progress"
  | "opened"
  | "seen"
  | "feedSeen"
  | "nodes"
  | "quality"
  | "dismissed"
  | "knownPasskeys"
  | "knownAddress"
  | "passkeyWish"
  | "takeover"
  | "pushChoice"
  | "payment"
> & { readonly kept: DeviceValue<Kept> };

/** A device: its key store and what it remembers, which outlive one controller. */
export function newDevice(): TestDevice {
  return {
    store: new core.MemorySecretStore(),
    messages: new core.MemoryMessageStore(),
    archive: new core.MemorySecretStore(),
    progress: memoryProgress(),
    opened: storedOpened(memoryStorage()),
    seen: storedSeen(memoryStorage()),
    feedSeen: storedFeedSeen(memoryStorage()),
    nodes: storedNodes(memoryStorage()),
    quality: storedQuality(memoryStorage()),
    dismissed: storedDismissed(memoryStorage()),
    knownPasskeys: storedKnown(memoryStorage()),
    knownAddress: storedAddress(memoryStorage()),
    passkeyWish: storedWish(memoryStorage()),
    takeover: storedTakeover(memoryStorage()),
    pushChoice: storedPushChoice(memoryStorage()),
    payment: storedPayment(memoryStorage()),
    kept: storedWords(memoryStorage()),
  };
}

/** What a test can add to or change in an environment. */
export type EnvironmentExtras = Partial<
  Pick<
    Environment,
    | "channel"
    | "push"
    | "persist"
    | "store"
    | "now"
    | "saveFile"
    | "pickSmallFile"
    | "loadCore"
    | "pickPhotos"
    | "encodePhoto"
    | "passkeys"
    | "oneTab"
    | "screenLock"
  >
>;

export function environmentFor(
  device: TestDevice,
  hub: { fetch: FetchFunction; hubRootKey: Uint8Array; baseUrl?: string },
  extras: EnvironmentExtras = {},
): SessionEnvironment {
  const baseUrl = hub.baseUrl ?? "https://hub.example";
  return {
    kind: "available",
    loadCore: async () => core,
    ...device,
    hub: {
      baseUrl,
      hubRootKey: hub.hubRootKey,
      allowCleartextSigning: baseUrl.startsWith("http:"),
    },
    fetch: hub.fetch,
    ...extras,
  };
}

/**
 * Channels between the tabs of one browser, in memory. Like a
 * `BroadcastChannel`, a message reaches every other endpoint, later, and
 * never the one that sent it.
 */
export function memoryChannels() {
  const endpoints = new Set<{ onChange: Parameters<SessionChannel["listen"]>[0] | undefined }>();
  return {
    /** One tab's end. */
    open(): SessionChannel {
      const endpoint: { onChange: Parameters<SessionChannel["listen"]>[0] | undefined } = {
        onChange: undefined,
      };
      endpoints.add(endpoint);
      return {
        post(ended) {
          for (const other of endpoints) {
            const onChange = other.onChange;
            // check-allow(test-clock): delivers the change on a later turn, as a real channel does.
            if (other !== endpoint && onChange !== undefined) setTimeout(onChange, 0, ended);
          }
        },
        listen(onChange) {
          endpoint.onChange = onChange;
          return () => {
            endpoint.onChange = undefined;
          };
        },
      };
    },
  };
}

/** A started controller, as the app holds one. */
export async function startedController(environment: SessionEnvironment) {
  const controller = new SessionController(environment);
  await controller.start();
  return controller;
}

/** Waits until the controller reaches a state that `test` accepts, or fails after `timeout`. */
export function stateMatching(
  controller: SessionController,
  test: (state: SessionState) => boolean,
  timeout = 10_000,
): Promise<SessionState> {
  return new Promise((resolve, reject) => {
    const check = () => {
      const state = controller.getState();
      if (!test(state)) return false;
      clearTimeout(timer);
      unsubscribe();
      resolve(state);
      return true;
    };
    const timer = setTimeout(() => {
      unsubscribe();
      reject(new Error(`state stayed ${JSON.stringify(controller.getState().status)}`));
    }, timeout);
    const unsubscribe = controller.subscribe(() => {
      check();
    });
    check();
  });
}
