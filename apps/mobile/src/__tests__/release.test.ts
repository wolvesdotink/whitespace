// What a release for the stores is made of: app.config.js and scripts/release.sh.

import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import appConfig from "../../app.config.js";

const before = { ...process.env };
const { PATH } = before;
afterEach(() => {
  process.env = { ...before };
});

it("opens the pages people send each other, the ones the web server names", () => {
  expect(appConfig({ config: {} }).ios).not.toHaveProperty("associatedDomains");
  Object.assign(process.env, { WS_WEB_APP_URL: "https://app.example.org" });
  const { ios, android } = appConfig({ config: {} });
  expect(ios.associatedDomains).toEqual(["applinks:app.example.org"]);
  const opened = android.intentFilters[0]?.data.map(
    (link: { pathPrefix: string }) => link.pathPrefix,
  );
  const served = readFileSync(join(__dirname, "../../../../docs/app-stores.md"), "utf8");
  const named = [...served.matchAll(/\{"\/":"(\/[a-z-]+\/)\*"\}/g)].map((match) => match[1]);
  expect(opened).toEqual(["/u/", "/post-comments/"]);
  expect(named).toEqual(opened);
});

it("builds nothing without a setting, or with the hub's secret key in place of the public one", () => {
  const folder = mkdtempSync(join(tmpdir(), "release-"));
  const run = (settings: Record<string, string>) =>
    spawnSync("bash", [join(__dirname, "../../scripts/release.sh"), "ios-unsigned", folder], {
      env: { PATH, NODE_ENV: "test", ...settings },
      encoding: "utf8",
    }).stderr;
  const key = join(folder, "root.secret");
  writeFileSync(key, `${"0".repeat(64)}\n`);
  const settings = {
    WS_HUB_URL: "https://hub.example.org",
    WS_HUB_ROOT_KEY: key,
    WS_WEB_APP_URL: "https://app.example.org",
    WS_APP_VERSION: "1.0.0",
  };
  expect(run(settings)).toContain("not set: WS_APP_BUILD\n");
  expect(run({ ...settings, WS_APP_BUILD: "1" })).toContain("is not a root.public");
});
