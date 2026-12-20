import type { Href } from "expo-router";

/**
 * The cost page's address, as its route file `src/app/platform-costs.tsx`
 * names it, and as `usePathname` gives it while the page shows. The links
 * to the page and the loading cover read it here.
 */
export const COSTS_PATH = "/platform-costs" satisfies Href;
