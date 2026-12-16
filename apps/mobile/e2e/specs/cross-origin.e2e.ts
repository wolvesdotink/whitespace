// The exported app against a hub on another origin: the export is built
// with the hub's own address, and the app's server forwards nothing, so
// every hub request crosses origins, with the preflights the browser sends
// and the CORS answers of the hub (root README, "Cross-origin requests").
//
// The guard of this file records requests to origins other than the app's
// and the hub's but does not refuse them: a route would make Playwright
// answer the preflights itself (`guardFor` in fixtures.ts).

import type { Page } from "@playwright/test";
import { expect, test } from "../fixtures";
import {
  appReady,
  expectProfileHeader,
  openDevice,
  openEditProfile,
  openProfile,
  secondAccount,
  signedInAccount,
  signOut,
} from "../support/app";
import { text } from "../support/messages";

test.use({ hubOrigin: "other" });

interface Exchange {
  readonly method: string;
  readonly url: string;
  /** The request's headers, names in lower case. */
  readonly sent: Record<string, string>;
  readonly status: number;
  readonly headers: Record<string, string>;
}

/**
 * Records every answer from `origin` to `page`, preflights included, from
 * Chromium's network events. Playwright's own events leave preflights out.
 */
async function exchangesWith(page: Page, origin: string): Promise<Exchange[]> {
  const seen: Exchange[] = [];
  const requests = new Map<string, { method: string; sent: Record<string, string> }>();
  const cdp = await page.context().newCDPSession(page);
  const lower = (headers: Record<string, unknown>) =>
    Object.fromEntries(
      Object.entries(headers).map(([name, value]) => [name.toLowerCase(), String(value)]),
    );
  cdp.on("Network.requestWillBeSent", ({ requestId, request }) => {
    requests.set(requestId, { method: request.method, sent: lower(request.headers) });
  });
  cdp.on("Network.responseReceived", ({ requestId, response }) => {
    if (new URL(response.url).origin !== origin) return;
    const request = requests.get(requestId);
    if (request === undefined) return;
    seen.push({
      ...request,
      url: response.url,
      status: response.status,
      headers: lower(response.headers),
    });
  });
  await cdp.send("Network.enable");
  return seen;
}

/** Whether the Fetch standard makes the browser ask first: a method or a header a page may not always send. */
function needsPreflight(call: Exchange): boolean {
  const simpleTypes = ["application/x-www-form-urlencoded", "multipart/form-data", "text/plain"];
  const type = call.sent["content-type"]?.split(";")[0]?.trim();
  return (
    !["GET", "HEAD", "POST"].includes(call.method) ||
    "whitespace-signature" in call.sent ||
    "x-request-id" in call.sent ||
    (type !== undefined && !simpleTypes.includes(type))
  );
}

test("the app works against a hub on another origin: creation, a refusal, an edit, a reload and signing out", async ({
  page,
  newContext,
  stack,
  shoot,
}) => {
  const hub = new URL(stack.hubUrl).origin;
  expect(hub, "the hub is on its own origin").not.toBe(new URL(stack.url).origin);
  const exchanges = await exchangesWith(page, hub);

  const other = await secondAccount(newContext);
  const own = await signedInAccount(page);
  await openProfile(page);
  await expectProfileHeader(page, own);
  await shoot(page, "profile");

  // A refusal's sentence shows, so the problem body is readable across origins.
  await openEditProfile(page);
  const handle = page.getByTestId("profile-handle");
  await handle.fill(other.profile.handle);
  await page.getByRole("button", { name: text("editProfile.save") }).click();
  await expect(
    page.getByRole("alert").filter({ hasText: text("profileForm.error.handleTaken") }),
  ).toBeVisible();
  await shoot(page, "edit handle taken");

  const edited = { handle: own.handle, name: "Robin Across" };
  const bio = "Calls the hub from another origin.";
  await handle.fill(own.handle);
  await page.getByTestId("profile-name").fill(edited.name);
  await page.getByTestId("profile-bio").fill(bio);
  await page.getByRole("button", { name: text("editProfile.save") }).click();
  await expectProfileHeader(page, edited);
  await expect(page.getByTestId("profile-header").getByText(bio)).toBeVisible();

  await page.reload();
  await appReady(page);
  await openProfile(page);
  await expectProfileHeader(page, edited);
  await expect(page.getByTestId("profile-header").getByText(bio)).toBeVisible();

  await openDevice(page);
  await signOut(page);
  await shoot(page, "signed out");

  // Every request that is not simple in the Fetch standard's sense had a
  // preflight for its address that allowed its method: a signed request
  // carries `whitespace-signature`, a write a JSON body or another method.
  // The browser keeps an answer for its max age, for every method it names.
  const preflights = exchanges.filter((exchange) => exchange.method === "OPTIONS");
  const calls = exchanges.filter((exchange) => exchange.method !== "OPTIONS");
  expect(calls.length, "requests to the hub").toBeGreaterThan(0);
  const allowed = (call: Exchange) =>
    preflights.some(
      (preflight) =>
        preflight.url === call.url &&
        (preflight.headers["access-control-allow-methods"] ?? "")
          .split(",")
          .map((method) => method.trim())
          .includes(call.method),
    );
  const unasked = calls
    .filter(needsPreflight)
    .filter((call) => !allowed(call))
    .map((call) => `${call.method} ${call.url}`);
  expect(unasked, "hub requests that needed a preflight and had none").toEqual([]);
  expect(calls.filter(needsPreflight).length, "requests that needed a preflight").toBeGreaterThan(
    0,
  );
  // The hub's own answer, not Playwright's: 204, a max age, and no
  // credentials, which Playwright's stand-in allows.
  for (const preflight of preflights) {
    expect(preflight, "a preflight answer").toMatchObject({
      status: 204,
      headers: { "access-control-allow-origin": "*", "access-control-max-age": "7200" },
    });
    expect(preflight.headers["access-control-allow-credentials"]).toBeUndefined();
  }
  for (const call of calls) {
    expect(call.headers["access-control-allow-origin"], `${call.method} ${call.url}`).toBe("*");
  }
});
