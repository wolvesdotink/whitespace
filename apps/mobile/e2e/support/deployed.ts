// The page under the policies that deploy/ sends, which the suite's own server
// leaves out.

import { readFileSync } from "node:fs";
import { join } from "node:path";
import type { Page } from "@playwright/test";
import { appDir } from "../harness/paths";

const caddyfile = readFileSync(join(appDir, "../../deploy/files/Caddyfile"), "utf8");
const header = (pattern: RegExp) => {
  const [, value] = pattern.exec(caddyfile) ?? [];
  if (value === undefined) throw new Error(`the Caddyfile holds no ${pattern}`);
  return value;
};
const CONTENT = header(/Content-Security-Policy "(default-src[^"]+)"/);
const PERMISSIONS = header(/Permissions-Policy "([^"]+)"/);

/** Serves the page as the web server does, but for the test hub, which has no HTTPS. */
export async function deployed(page: Page, hubUrl: string, permissions = PERMISSIONS) {
  await page.route("**/*", async (route) => {
    if (route.request().resourceType() !== "document") return route.fallback();
    const response = await route.fetch();
    const policy = CONTENT.replace("connect-src 'self'", `connect-src 'self' ${hubUrl}`);
    return route.fulfill({
      response,
      headers: {
        ...response.headers(),
        "content-security-policy": policy,
        "permissions-policy": permissions,
      },
    });
  });
}
