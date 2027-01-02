// A phone's push: Apple's device token, Google's installation id or the address
// of a distributor, from the app's own module (modules/push).

import { requireNativeModule } from "expo";
import { Platform } from "react-native";
import { GOOGLE, type PushPlatform, type PushWay } from "./push";

type Push = {
  addListener(event: "pressed" | "changed", onEvent: () => void): { remove(): void };
  permission(): ReturnType<PushPlatform["permission"]>;
  ask(): Promise<boolean>;
  register(): Promise<string>;
  end(): Promise<void>;
  /** Whether a notification was pressed since the last call. */
  takePress(): boolean;
  /** These four on Android alone. */
  ways(): Promise<PushWay[]>;
  picked(): string;
  pick(way: string): Promise<void>;
  registerAtDistributor(key: string, title: string, body: string): Promise<string>;
};

/** Apple answers nothing at all while it cannot be reached. */
const PATIENCE_MS = 30_000;

export function nativePush(): PushPlatform {
  const native = requireNativeModule<Push>("WhitespacePush");
  let changed = () => {};
  const android = Platform.OS === "android";
  const byDistributor = () => android && native.picked() !== GOOGLE;
  return {
    get kind() {
      if (!android) return "apple";
      return byDistributor() ? "unified_push" : "google";
    },
    ...(android && {
      choice: {
        ways: () => native.ways(),
        picked: () => native.picked(),
        pick: (way: string) => native.pick(way),
      },
    }),
    permission: () => native.permission(),
    ask: () => native.ask(),
    subscribe: (key, words) =>
      new Promise((resolve, reject) => {
        let waits = true;
        const late = setTimeout(() => {
          waits = false;
          reject(new Error("no answer"));
        }, PATIENCE_MS);
        const asked = byDistributor()
          ? native.registerAtDistributor(key, words.title, words.body)
          : native.register();
        asked
          .then((address) => (waits ? resolve(address) : changed()), reject)
          .finally(() => clearTimeout(late));
      }),
    end: () => native.end(),
    listen: (onMessage) => {
      const pressed = () => {
        if (native.takePress()) onMessage("pressed");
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
