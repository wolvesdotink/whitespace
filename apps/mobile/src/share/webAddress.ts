import { type Href, Link } from "expo-router";
import { Platform } from "react-native";
import { buildWebUrl } from "../session/config";

/** The origin of the web app: the page's own, or in an installed app the one its build names. */
const webOrigin = () => (Platform.OS === "web" ? location.origin : buildWebUrl());

/** The address `page` has at `origin`, or `null` when that is no web address. */
export function webAddress(page: Href, origin = webOrigin()): string | null {
  try {
    const url = new URL(Link.resolveHref(page), origin);
    return /^https?:$/.test(url.protocol) ? url.href : null;
  } catch {
    return null;
  }
}
