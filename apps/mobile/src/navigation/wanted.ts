import { useGlobalSearchParams, usePathname, useRouter, useSegments } from "expo-router";
import { createContext, useEffect, useRef } from "react";
import { TABS } from "./tabs";

/** A page of the root stack, as a guard's `redirectTo` names one. */
export type WantedPage = { readonly name: string; readonly params: object };

/** The routes a person without an account reads: an account's page, and a post with its comments. */
const VISITOR_PAGES = ["u", "post-comments"];

/** The routes that lead to no page: open to everybody, or steps on the way to an account. */
const PASSED_BY = [
  "platform-costs",
  "legal-texts",
  "report-content",
  "+not-found",
  "welcome",
  "sign-in-with-phrase",
  "recovery-phrase",
];

/** Whether the page a person came for needs an account, for the welcome screen to say so. */
export const PageNeedsAccount = createContext(false);

/**
 * The page a person came for before they had an account, to lead there once
 * they do: the address the app opened at, or the visitor's page they left
 * for the welcome screen. It is kept in this tab's memory and forgotten
 * once somebody is signed in, so it never outlives a sign-out.
 */
export function useWantedPage(status: "loading" | "none" | "other", signedIn: boolean) {
  const router = useRouter();
  const segments: readonly string[] = useSegments();
  const pathname = usePathname();
  const params = useGlobalSearchParams();
  const wanted = useRef<WantedPage | null>(null);
  // A visitor's page stays under the welcome screen until a step of
  // onboarding closes its guard, so a sign-in in one step finds it there.
  const inStack = useRef(false);
  const [group = ""] = segments;
  const comes =
    status === "loading"
      ? pathname !== "/" && !PASSED_BY.includes(group)
      : status === "none" && VISITOR_PAGES.includes(group);
  if (comes) {
    wanted.current = { name: segments.join("/"), params };
    inStack.current = status === "none";
  } else if (status === "other" && !signedIn) inStack.current = false;
  // After the render that closed the welcome screen's guard and led to the
  // page. A guard leads to the tabs but not to one of them.
  useEffect(() => {
    if (!signedIn) return;
    const tab = TABS.find(({ name }) => wanted.current?.name === `(tabs)/${name}`)?.name;
    if (tab !== undefined && tab !== "index") router.navigate(`/${tab}`);
    wanted.current = null;
  }, [signedIn, router]);
  const page = wanted.current;
  return {
    /** What the closed guard leads to, or null for what is left in the stack, else the tabs. */
    onwards:
      signedIn && !inStack.current && page !== null && !page.name.startsWith("(tabs)")
        ? page
        : null,
    needsAccount: page !== null && !VISITOR_PAGES.some((name) => page.name.startsWith(`${name}/`)),
  };
}
