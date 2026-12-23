// A phone's push: Apple's device token or Google's installation id, from the
// app's own module (modules/push).

import { requireNativeModule } from "expo";
import { Platform } from "react-native";
import type { PushPlatform } from "./push";

type Push = {
  addListener(event: "pressed" | "changed", onEvent: () => void): { remove(): void };
  permission(): ReturnType<PushPlatform["permission"]>;
  ask(): Promise<boolean>;
  register(): Promise<string>;
  end(): Promise<void>;
  /** Whether a notification was pressed since the last call. */
  takePress(): boolean;
};

/** Apple answers nothing at all while it cannot be reached. */
const PATIENCE_MS = 30_000;

export function nativePush(): PushPlatform {
  const native = requireNativeModule<Push>("WhitespacePush");
  let changed = () => {};
  return {
    kind: Platform.OS === "ios" ? "apple" : "google",
    permission: () => native.permission(),
    ask: () => native.ask(),
    subscribe: () =>
      new Promise((resolve, reject) => {
        let waits = true;
        const late = setTimeout(() => {
          waits = false;
          reject(new Error("no answer"));
        }, PATIENCE_MS);
        native
          .register()
          .then((address) => (waits ? resolve(address) : changed()), reject)
          .finally(() => clearTimeout(late));
      }),
    end: () => native.end(),
    listen: (onMessage) => {
      const pressed = () => {
        if (native.takePress()) onMessage("open_devices");
      };
      changed = () => onMessage("subscription_changed");
      const heard = [
        native.addListener("pressed", pressed),
        native.addListener("changed", () => changed()),
      ];
      // The press that started the app came before anyone listened.
      pressed();
      return () => {
        changed = () => {};
        for (const one of heard) one.remove();
      };
    },
  };
}
