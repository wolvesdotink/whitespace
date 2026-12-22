// Builds session environments for tests: the real client core, a store in
// memory and a hub of the test's choice.

import type { FetchFunction } from "@whitespace/api-client";
import type { SecretStore } from "@whitespace/crypto";
import * as core from "@whitespace/crypto";
import { type DeviceSeen, storedSeen } from "../notifications/seen";
import { SessionController, type SessionState } from "../session/controller";
import type { SessionChannel, SessionEnvironment } from "../session/environment-types";
import { memoryProgress, type ProgressStore } from "../session/progress";
import { type DeviceOpened, storedOpened } from "../stories/opened";
import { memoryStorage } from "./memoryStorage";

export type TestDevice = {
  store: SecretStore;
  progress: ProgressStore;
  opened: DeviceOpened;
  seen: DeviceSeen;
};

/**
 * A device: its key store, its onboarding progress, its opened stories and
 * its remembered notification id, which outlive one controller.
 */
export function newDevice(): TestDevice {
  return {
    store: new core.MemorySecretStore(),
    progress: memoryProgress(),
    opened: storedOpened(memoryStorage()),
    seen: storedSeen(memoryStorage()),
  };
}

/** What a test can add to or change in an environment. */
export type EnvironmentExtras = Partial<
  Pick<
    Extract<SessionEnvironment, { kind: "available" }>,
    "channel" | "persist" | "store" | "now" | "saveFile" | "loadCore" | "pickPhotos" | "encodePhoto"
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
    store: device.store,
    progress: device.progress,
    opened: device.opened,
    seen: device.seen,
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
