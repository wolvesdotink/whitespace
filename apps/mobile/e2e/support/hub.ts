// Network conditions between the page and the hub.

import type { Page } from "@playwright/test";

const { hubRoutes } = require("../../hubProxy") as { hubRoutes: () => RegExp };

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
  const handler = (route: import("@playwright/test").Route) => route.abort("connectionrefused");
  await page.route(isHubRequest, handler);
  return () => page.unroute(isHubRequest, handler);
}

/**
 * Holds back the client core chunk until the returned function is called,
 * as on a very slow connection.
 */
export async function holdCore(page: Page, coreChunk: string): Promise<() => void> {
  let release = () => {};
  const arrived = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route(
    (url) => url.pathname === coreChunk,
    async (route) => {
      await arrived;
      await route.continue();
    },
  );
  return release;
}
