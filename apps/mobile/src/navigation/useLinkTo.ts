import { type Href, Link, useRouter } from "expo-router";

/** What a `PillButton` with the link role takes to go to one place. */
export type LinkProps = { role: "link"; href: string; onPress: () => void };

/**
 * Makes the props of a `PillButton` that goes to `href`, from the one
 * destination: its address, which the web build puts on the anchor, and the
 * router's step there, which runs instead of a page load. `replace` takes
 * the place of the current screen in the history, as `router.replace` does.
 */
export function useLinkTo(): (href: Href, how?: "push" | "replace") => LinkProps {
  const router = useRouter();
  return (href, how = "push") => ({
    role: "link",
    href: Link.resolveHref(href),
    onPress: () => (how === "push" ? router.push(href) : router.replace(href)),
  });
}
