import { Platform } from "react-native";

const SYSTEMS: readonly [RegExp, string][] = [
  [/iPhone/, "iPhone"],
  [/iPad/, "iPad"],
  [/Android/, "Android"],
  [/CrOS/, "ChromeOS"],
  [/Windows/, "Windows"],
  [/Macintosh/, "Mac"],
  [/Linux/, "Linux"],
];

/**
 * What the account's list calls a passkey that is made here: the system of
 * this device. The app cannot see which password manager keeps it.
 */
export function deviceName(agent = globalThis.navigator?.userAgent ?? ""): string {
  if (Platform.OS === "ios") return Platform.isPad ? "iPad" : "iPhone";
  if (Platform.OS === "android") return "Android";
  return SYSTEMS.find(([known]) => known.test(agent))?.[1] ?? "Passkey";
}
