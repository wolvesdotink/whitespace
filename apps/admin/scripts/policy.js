// Writes the hub's origin, and the operations service's if the build names
// one, into the content security policy of an export: `connect-src` names
// those and the app's own files. Run after `expo export`, as `pnpm export:web` does:
// `node scripts/policy.js <export folder>`, with `EXPO_PUBLIC_HUB_URL` and
// `EXPO_PUBLIC_OPS_URL` set as for the export. A page whose placeholder
// was not filled reaches neither of them, so a forgotten step fails closed.

const { readFileSync, writeFileSync } = require("node:fs");
const { join } = require("node:path");

const PLACEHOLDER = "%HUB_ORIGIN%";
// What `readHub` in src/device/hub.ts takes: `https:` with a host of
// letters, digits, dots and hyphens, or `http:` on this machine. `URL`
// keeps `*` and `;` in a host; in the policy the first is a wildcard and
// the second ends the directive.
const ORIGIN = /^(https:\/\/[a-z0-9.-]+|http:\/\/(localhost|127\.0\.0\.1|\[::1\]))(:\d{1,5})?$/;

/** The origin of `url` if the policy may name it, as `name`'s. */
function originOf(name, url) {
  const { origin } = new URL(url);
  if (!ORIGIN.test(origin)) throw new Error(`the ${name}'s origin cannot go into the policy`);
  return origin;
}

/**
 * What `connect-src` names: the hub's origin of `hubUrl`, then the
 * operations service's of `opsUrl` if given, which must be an origin
 * alone, as `readOps` in src/device/hub.ts takes it.
 */
function connectOrigins(hubUrl, opsUrl) {
  let origins = originOf("hub", hubUrl);
  if (opsUrl !== undefined) {
    const ops = originOf("operations service", opsUrl);
    if (`${ops}/` !== new URL(opsUrl).href || /[?#]/.test(opsUrl)) {
      throw new Error("the operations service's address must be an origin alone");
    }
    origins = `${origins} ${ops}`;
  }
  return origins;
}

/** Fills the policy of the export in `dir` for `hubUrl` and, if given, `opsUrl`. */
function writePolicy(dir, hubUrl, opsUrl) {
  const origins = connectOrigins(hubUrl, opsUrl);
  const page = join(dir, "index.html");
  const html = readFileSync(page, "utf8");
  if (!html.includes(PLACEHOLDER)) throw new Error(`${page} holds no ${PLACEHOLDER} to fill`);
  writeFileSync(page, html.replaceAll(PLACEHOLDER, origins));
}

module.exports = { connectOrigins, writePolicy };

if (require.main === module) {
  const [dir] = process.argv.slice(2);
  const { EXPO_PUBLIC_HUB_URL: hubUrl, EXPO_PUBLIC_OPS_URL: opsUrl } = process.env;
  if (dir === undefined || hubUrl === undefined) {
    throw new Error("usage: EXPO_PUBLIC_HUB_URL=<hub> node scripts/policy.js <export folder>");
  }
  writePolicy(dir, hubUrl, opsUrl === "" ? undefined : opsUrl);
}
