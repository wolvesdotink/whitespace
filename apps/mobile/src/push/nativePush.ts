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
  return {
    kind: Platform.OS === "ios" ? "apple" : "google",
    permission: () => native.permission(),
    ask: () => native.ask(),
    subscribe: () =>
      new Promise((resolve, reject) => {
        const late = setTimeout(() => reject(new Error("no answer")), PATIENCE_MS);
        native
          .register()
          .then(resolve, reject)
          .finally(() => clearTimeout(late));
      }),
    end: () => native.end(),
    listen: (onMessage) => {
      const pressed = () => {
        if (native.takePress()) onMessage("open_devices");
      };
      const heard = [
        native.addListener("pressed", pressed),
        native.addListener("changed", () => onMessage("subscription_changed")),
      ];
      // The press that started the app came before anyone listened.
      pressed();
      return () => {
        for (const one of heard) one.remove();
      };
    },
  };
}
