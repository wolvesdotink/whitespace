// Writes the hub's origin into the content security policy of an export:
// `connect-src` names only the hub. Run after `expo export`, as
// `pnpm export:web` does: `node scripts/policy.js <export folder>`, with
// `EXPO_PUBLIC_HUB_URL` set as for the export. A page whose placeholder
// was not filled may connect nowhere, so a forgotten step fails closed.

const { readFileSync, writeFileSync } = require("node:fs");
const { join } = require("node:path");

const PLACEHOLDER = "%HUB_ORIGIN%";

/** Fills the policy of the export in `dir` with the origin of `hubUrl`. */
function writePolicy(dir, hubUrl) {
  const { origin } = new URL(hubUrl);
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
