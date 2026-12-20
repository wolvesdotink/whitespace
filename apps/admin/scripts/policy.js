// Writes the hub's origin into the content security policy of an export:
// `connect-src` names only the hub. Run after `expo export`, as
// `pnpm export:web` does: `node scripts/policy.js <export folder>`, with
// `EXPO_PUBLIC_HUB_URL` set as for the export. A page whose placeholder
// was not filled may connect nowhere, so a forgotten step fails closed.

const { readFileSync, writeFileSync } = require("node:fs");
const { join } = require("node:path");

const PLACEHOLDER = "%HUB_ORIGIN%";
// What `readHub` in src/device/hub.ts takes: `https:` with a host of
// letters, digits, dots and hyphens, or `http:` on this machine. `URL`
// keeps `*` and `;` in a host; in the policy the first is a wildcard and
// the second ends the directive.
const ORIGIN = /^(https:\/\/[a-z0-9.-]+|http:\/\/(localhost|127\.0\.0\.1|\[::1\]))(:\d{1,5})?$/;

/** Fills the policy of the export in `dir` with the origin of `hubUrl`. */
function writePolicy(dir, hubUrl) {
  const { origin } = new URL(hubUrl);
  if (!ORIGIN.test(origin)) throw new Error("the hub's origin cannot go into the policy");
  const page = join(dir, "index.html");
  const html = readFileSync(page, "utf8");
  if (!html.includes(PLACEHOLDER)) throw new Error(`${page} holds no ${PLACEHOLDER} to fill`);
  writeFileSync(page, html.replaceAll(PLACEHOLDER, origin));
}

module.exports = { writePolicy };

if (require.main === module) {
  const [dir] = process.argv.slice(2);
  const hubUrl = process.env.EXPO_PUBLIC_HUB_URL;
  if (dir === undefined || hubUrl === undefined) {
    throw new Error("usage: EXPO_PUBLIC_HUB_URL=<hub> node scripts/policy.js <export folder>");
  }
  writePolicy(dir, hubUrl);
}
