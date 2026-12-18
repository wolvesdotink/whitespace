import type { LinkTarget } from "@whitespace/ui";
import { type Href, Link, useRouter } from "expo-router";
import { useCallback } from "react";

/**
 * Makes the props of a link that goes to `href`, such as a `PillButton`
 * with the link role, from the one destination: its address, which the web
 * build puts on the anchor, and the router's step there, which runs instead
 * of a page load. `replace` takes the place of the current screen in the
 * history, as `router.replace` does. The function stays the same while
 * the router does, so a list can keep it in its memo.
 */
export function useLinkTo(): (
  href: Href,
  how?: "push" | "replace",
) => { role: "link" } & LinkTarget {
  const router = useRouter();
  return useCallback(
    (href, how = "push") => ({
      role: "link",
      href: Link.resolveHref(href),
      onPress: () => (how === "push" ? router.push(href) : router.replace(href)),
    }),
    [router],
  );
}
