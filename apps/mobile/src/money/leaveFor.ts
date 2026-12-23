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
