// Opens both web apps through the proxy in Chromium. The admin app draws its
// first screen; in the app a person signs up with the link INVITATION, keeps
// the account with a passkey and posts a photo, which takes the WebAssembly
// core, the photo worker, uploads and blob images. Nothing may break either
// content security policy.

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { png } from "../../packages/crypto/test/png.ts";

const require = createRequire(new URL("../../apps/mobile/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const texts = new URL("../../packages/i18n/messages/en.json", import.meta.url);
const text = JSON.parse(readFileSync(texts, "utf8"));
const browser = await chromium.launch({
  args: [`--host-resolver-rules=MAP *.example.org ${process.env.HUB_IP}`],
});

async function open(url) {
  const page = await browser.newPage({ ignoreHTTPSErrors: true, locale: "en-US" });
  const refused = [];
  page.on("console", (line) => {
    if (/Content Security Policy/.test(line.text())) refused.push(line.text());
  });
  const answer = await page.goto(url);
  const headers = answer.headers();
  assert.match(headers["content-security-policy"], /frame-ancestors 'none'/);
  assert.equal(headers["x-content-type-options"], "nosniff");
  assert.match(headers["strict-transport-security"], /max-age/);
  await page.getByRole("button").first().waitFor();
  return { page, refused };
}

const admin = await open("https://admin.example.org/");
assert.deepEqual(admin.refused, []);

const { page, refused } = await open(process.env.INVITATION);
// Stands in for the finger or face of the person: Chromium answers each passkey sheet by itself.
const devtools = await page.context().newCDPSession(page);
await devtools.send("WebAuthn.enable");
await devtools.send("WebAuthn.addVirtualAuthenticator", {
  options: {
    protocol: "ctap2",
    ctap2Version: "ctap2_1",
    transport: "internal",
    hasResidentKey: true,
    hasUserVerification: true,
    hasPrf: true,
    isUserVerified: true,
  },
});
const press = (role, id) => page.getByRole(role, { name: text[id], exact: true }).click();
await press("button", "welcome.create");
await page.getByTestId("profile-handle").fill("carol_example");
await page.getByTestId("profile-name").fill("Carol");
await press("button", "profileSetup.savePasskey");
await press("tab", "tabs.create");
const picked = page.waitForEvent("filechooser");
await page.getByTestId("compose-add-photos").click();
const photo = { name: "photo.png", mimeType: "image/png", buffer: Buffer.from(png(320, 240, 3)) };
await (await picked).setFiles(photo);
await page.getByTestId("compose-text").fill("Through the proxy");
await press("button", "compose.post");
// The app fetches a photo only near the window, and the page's own header may fill it.
const posted = page.getByTestId("own-timeline").getByRole("img", {
  name: text["timeline.imageWithoutAlt"],
  exact: true,
});
await posted.scrollIntoViewIfNeeded();
await page.waitForFunction(() =>
  [...document.querySelectorAll("[data-testid=own-timeline] img")].some(
    (image) => image.src.startsWith("blob:") && image.naturalWidth === 320,
  ),
);
assert.deepEqual(refused, []);
await browser.close();
