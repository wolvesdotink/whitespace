import { Linking, Platform } from "react-native";

/**
 * Leaves for a page of the provider: on the web in this tab, to which the
 * provider sends the browser back, on a phone in its browser. Answers whether
 * the phone opened it.
 */
export async function leaveFor(page: string): Promise<boolean> {
  if (Platform.OS === "web") {
    window.location.assign(page);
    return true;
  }
  return Linking.openURL(page).then(
    () => true,
    () => false,
  );
}

const RECEIVER = "whitespace.receiving";

/**
 * Leaves to set up receiving money, for `organisation` or, without one, for
 * the account itself. The provider sends every browser back to one address,
 * so this tab keeps for whom it left until it leaves again or closes.
 */
export function leaveToReceive(page: string, organisation?: string): Promise<boolean> {
  try {
    if (organisation === undefined) globalThis.sessionStorage?.removeItem(RECEIVER);
    else globalThis.sessionStorage?.setItem(RECEIVER, organisation);
  } catch {
    // A browser that keeps nothing shows the account's own page on the way back.
  }
  return leaveFor(page);
}

/** The organisation this tab left for last, if it did. */
export function leftFor(): string | undefined {
  try {
    return globalThis.sessionStorage?.getItem(RECEIVER) ?? undefined;
  } catch {
    return undefined;
  }
}
