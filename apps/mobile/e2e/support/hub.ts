// Network conditions between the page and the hub.

import type { Page, Route } from "@playwright/test";
import { hubRoutes } from "../../hubProxy";

const routes = hubRoutes();

/** Whether `url` is a request to the hub, by the same rules the server forwards by. */
export function isHubRequest(url: URL): boolean {
  return routes.test(`${url.pathname}${url.search}`);
}

/**
 * Makes the hub unreachable for `page`: every hub request fails as a refused
 * connection, as when the hub is down. Returns a function that brings it back.
 */
export async function hubDown(page: Page): Promise<() => Promise<void>> {
  const handler = (route: Route) => route.abort("connectionrefused");
  await page.route(isHubRequest, handler);
  return () => page.unroute(isHubRequest, handler);
}

export interface HeldCore {
  /** Whether the page has asked for the core. */
  requested(): boolean;
  /** Lets the core through. */
  release(): void;
}

/** Holds back the client core chunk until `release`, as on a very slow connection. */
export async function holdCore(page: Page, coreChunk: string): Promise<HeldCore> {
  let asked = false;
  let release = () => {};
  const arrived = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(
    (url) => url.pathname === coreChunk,
    async (route) => {
      asked = true;
      await arrived;
      await route.continue();
    },
  );
  return { requested: () => asked, release };
}
