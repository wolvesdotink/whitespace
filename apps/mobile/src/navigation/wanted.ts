import type { MessageId } from "@whitespace/i18n";
import { type Href, useGlobalSearchParams, usePathname, useRouter, useSegments } from "expo-router";
import { type ContextType, createContext, useEffect, useMemo, useRef } from "react";
import { Linking, Platform } from "react-native";
import { redirectSystemPath } from "../app/+native-intent";
import { openReportHref } from "../report/openReport";

/** The routes a person without an account reads: an account's page, who supports it, and a post with its comments. */
const VISITOR_PAGES = ["u", "supporters", "post-comments"];

/** The routes that lead to no page: open to everybody, or steps on the way to an account. */
const PASSED_BY = [
  "platform-costs",
  "legal-texts",
  "transparency-report",
  "report-content",
  "stop",
  "from-provider",
  "invitation",
  "+not-found",
  "welcome",
  "sign-in",
  "sign-in-with-phrase",
  "sign-in-with-device",
  "way-back",
  "recovery-phrase",
];

/** The routes a stranger cannot read, and whose content they can report by its address. */
const REPORTED_PAGES = ["account-stories", "organisation-page", "project-page"];

/**
 * What the welcome screen says about the page a person came for, and the way
 * to report it without an account where there is one, or `null` for nothing.
 */
export const PageNeedsAccount = createContext<{
  readonly say: MessageId;
  readonly report: Href | null;
} | null>(null);

/**
 * Leads a person to the page they came for before they had an account, once
 * they do: the address the app opened at, or the visitor's page they left
 * for the welcome screen. It is kept in this tab's memory and forgotten
 * once somebody is signed in, when the session of `account` ends before
 * that, and when a visitor goes back from their page. Answers what to say
 * when the page they came for needs an account.
 */
export function useWantedPage(
  status: "loading" | "visitor" | "other",
  account: string | null,
  signedIn: boolean,
): ContextType<typeof PageNeedsAccount> {
  const router = useRouter();
  const segments: readonly string[] = useSegments();
  const pathname = usePathname();
  const params = useGlobalSearchParams();
  const wanted = useRef<{
    readonly href: Href | null;
    readonly needsAccount: boolean;
    readonly report?: Href;
  } | null>(null);
  // The page stays in the stack until a guard closes on it, so a start with
  // an account, and a sign-in in one step, find it there.
  const inStack = useRef(false);
  const last = useRef(account);
  if (last.current !== null && last.current !== account) wanted.current = null;
  last.current = account;
  const [group = ""] = segments;
  const comes =
    status === "loading"
      ? pathname !== "/" && !PASSED_BY.includes(group)
      : status === "visitor" && VISITOR_PAGES.includes(group);
  if (comes) {
    // Relative, since the routes' types take no other address that is not in the code.
    const href = { pathname: `./${segments.join("/")}` as const, params };
    wanted.current = {
      href,
      needsAccount: !VISITOR_PAGES.includes(group),
      ...(REPORTED_PAGES.includes(group) && { report: openReportHref(href) }),
    };
  } else if (status === "loading" && wanted.current !== null) {
    // Its guard is open to an account alone, as that of the deletion of the
    // account, where no link may land somebody.
    wanted.current = { href: null, needsAccount: true };
  }
  const needsAccount = wanted.current?.needsAccount === true;
  if (comes) inStack.current = true;
  else if (!signedIn && (status === "other" || needsAccount)) inStack.current = false;
  // Leaving for the welcome screen by a link keeps the page to go back to.
  useEffect(() => {
    if (status === "visitor" && !comes && inStack.current && !router.canGoBack()) {
      wanted.current = null;
    }
  }, [status, comes, router]);
  // The router drops a link that reaches the running app of a phone during
  // onboarding, since the guards are closed. A browser starts the app anew.
  const onboarding = status === "other" && !signedIn;
  useEffect(() => {
    if (!onboarding || Platform.OS === "web") return;
    const links = Linking.addEventListener("url", ({ url }) => {
      const path = redirectSystemPath({ path: url, initial: false });
      if (path === null) return;
      wanted.current = { href: `./${path.slice(1)}` as const, needsAccount: false };
    });
    return () => links.remove();
  }, [onboarding]);
  // After the render that led to the home tab: a guard's `redirectTo` would open
  // the page before it hears that it is in view, and it would not load.
  useEffect(() => {
    if (!signedIn) return;
    const href = wanted.current?.href;
    wanted.current = null;
    if (href && !inStack.current) router.navigate(href);
  }, [signedIn, router]);
  const { href = null, report = null } = wanted.current ?? {};
  const say = href === null ? "welcome.formNeedsAccount" : "welcome.pageNeedsAccount";
  // The same while it says the same, so the screens that read it do not draw again.
  return useMemo(() => (needsAccount ? { say, report } : null), [needsAccount, say, report]);
}
