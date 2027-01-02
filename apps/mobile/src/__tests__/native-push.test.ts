// A phone's side of a push: what the app hears of the module, and the texts
// that the phone shows while the app is closed.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import { MESSAGES } from "@whitespace/i18n";
import { Platform } from "react-native";
import appConfig from "../../app.config.js";
import { nativePush } from "../push/nativePush";
import type { PushMessage } from "../push/push";

let pressed = false;
let picked = "";
let answer = (_address: string) => {};
const events = new Map<string, () => void>();
const mockModule = {
  addListener: (name: string, onEvent: () => void) => {
    events.set(name, onEvent);
    return { remove: () => events.delete(name) };
  },
  takePress: () => {
    const was = pressed;
    pressed = false;
    return was;
  },
  register: () =>
    new Promise<string>((resolve) => {
      answer = resolve;
    }),
  picked: () => picked,
  registerAtDistributor: async (...told: string[]) => told.join(),
};
jest.mock("expo", () => ({ requireNativeModule: () => mockModule }));

it("hears of a press that started the app, once, and of each later one", () => {
  const heard: PushMessage[] = [];
  pressed = true;
  nativePush().listen((message) => heard.push(message));
  expect(heard).toEqual(["pressed"]);
  events.get("pressed")?.();
  expect(heard).toHaveLength(1);
  pressed = true;
  events.get("pressed")?.();
  expect(heard).toHaveLength(2);
});

it("does not wait for ever for an address, and tells the app of a late one", async () => {
  jest.useFakeTimers();
  const push = nativePush();
  const heard: PushMessage[] = [];
  push.listen((message) => heard.push(message));
  const asked = push.subscribe("", { title: "", body: "", opens: "/inbox" });
  jest.advanceTimersByTime(30_000);
  await expect(asked).rejects.toThrow("no answer");
  jest.useRealTimers();
  answer("late");
  await Promise.resolve();
  expect(heard).toEqual(["subscription_changed"]);
});

it("asks the picked distributor for an address, with the hub's key and the words", async () => {
  jest.replaceProperty(Platform, "OS", "android");
  const push = nativePush();
  expect(push.kind).toBe("google");
  picked = "org.example.distributor";
  expect(push.kind).toBe("unified_push");
  const words = { title: "title", body: "body", opens: "/inbox" } as const;
  expect(await push.subscribe("key", words)).toBe("key,title,body");
});

it("gives a phone the texts that the hub names, in en", () => {
  const language = "en";
  const hub = readFileSync(join(__dirname, "../../../../crates/ws-phone-push/src/lib.rs"), "utf8");
  const { ios, android } = appConfig({ config: {} }).locales[language];
  for (const [text, title, body] of [
    ["SignIn", "push.title", "push.body"],
    ["News", "push.newsTitle", "push.newsBody"],
  ] as const) {
    const names = new RegExp(`PushText::${text} => \\("(\\w+)", "(\\w+)"\\)`).exec(hub);
    const [, titleName = "", bodyName = ""] = names ?? [];
    for (const texts of [ios["Localizable.strings"], android]) {
      expect(texts).toMatchObject({
        [titleName]: MESSAGES[language][title],
        [bodyName]: MESSAGES[language][body],
      });
    }
  }
});

it.each(["en", "de"] as const)(
  "writes every message of the phone, and no other, in %s",
  (language) => {
    // With and without the videos, which change what the camera is for.
    const written = ["", "on"].flatMap((EXPO_PUBLIC_RECORDINGS) => {
      Object.assign(process.env, { EXPO_PUBLIC_RECORDINGS });
      const { ios, android } = appConfig({ config: {} }).locales[language];
      const { "Localizable.strings": push, ...permissions } = ios;
      return [android, push, permissions].flatMap((texts) => Object.values(texts));
    });
    Reflect.deleteProperty(process.env, "EXPO_PUBLIC_RECORDINGS");
    const file = `../../../../packages/i18n/messages/phone/${language}.json`;
    expect(new Set(written)).toEqual(new Set(Object.values(jest.requireActual(file))));
  },
);
