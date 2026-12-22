import { buildHubSettings, readHubConfig } from "./config";

/**
 * The address of the build's hub, for requests that need no session, or
 * null when the build names none.
 */
export function publicHubUrl(): string | null {
  const origin = typeof location === "undefined" ? undefined : location.origin;
  const hub = readHubConfig(buildHubSettings(), origin);
  return hub.ok ? hub.config.baseUrl : null;
}
