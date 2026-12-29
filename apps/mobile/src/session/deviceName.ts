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
export function deviceName(): string {
  if (Platform.OS === "ios") return Platform.isPad ? "iPad" : "iPhone";
  if (Platform.OS === "android") return "Android";
  const { userAgent = "", maxTouchPoints = 0 } = globalThis.navigator ?? {};
  const name = SYSTEMS.find(([known]) => known.test(userAgent))?.[1] ?? "Passkey";
  // Safari on an iPad calls itself a Mac, and no Mac has a touch screen.
  return name === "Mac" && maxTouchPoints > 0 ? "iPad" : name;
}
