// What a release for the stores is made of: app.config.js and scripts/release.sh.

import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { MESSAGES } from "@whitespace/i18n";
import appConfig from "../../app.config.js";

const before = { ...process.env };
const { PATH } = before;
let leftover: string | undefined;
afterEach(() => {
  process.env = { ...before };
  if (leftover !== undefined) rmSync(leftover, { recursive: true });
  leftover = undefined;
});

it("opens the pages people send each other, the ones the web server names", () => {
  expect(appConfig({ config: {} }).ios).not.toHaveProperty("associatedDomains");
  Object.assign(process.env, { WS_WEB_APP_URL: "https://app.example.org" });
  const { ios, android } = appConfig({ config: {} });
  expect(ios.associatedDomains).toEqual([
    "applinks:app.example.org",
    "webcredentials:app.example.org",
  ]);
  const opened = android.intentFilters[0]?.data.map(
    (link: { pathPrefix: string }) => link.pathPrefix,
  );
  const served = readFileSync(join(__dirname, "../../../../deploy/setup.sh"), "utf8");
  const named = [...served.matchAll(/\{"\/":"(\/[a-z-]+\/)\*"\}/g)].map((match) => match[1]);
  expect(opened).toEqual([
    "/u/",
    "/post-comments/",
    "/organisation-page/",
    "/project-page/",
    "/account-stories/",
  ]);
  expect(named).toEqual(opened);
});

it("builds no app for people that does not say which host its passkeys belong to", () => {
  Object.assign(process.env, { NODE_ENV: "production" });
  expect(() => appConfig({ config: {} })).toThrow("EXPO_PUBLIC_WEB_APP_URL");
  Object.assign(process.env, { EXPO_PUBLIC_WEB_APP_URL: "http://localhost" });
  expect(() => appConfig({ config: {} })).not.toThrow();
});

it.each([
  ["on", { en: /^The microphone is for the sound/, de: /^Das Mikrofon ist für den Ton/ }],
  ["", { en: /^undefined$/, de: /^undefined$/ }],
])(
  "tells an iPhone what the microphone is for where the app films (%j), and has Android ask for none",
  async (EXPO_PUBLIC_RECORDINGS, texts) => {
    // What `expo prebuild` would write, after every plugin.
    const made = spawnSync("npx", ["expo", "config", "--type", "introspect", "--json"], {
      cwd: join(__dirname, "../.."),
      env: { ...process.env, EXPO_PUBLIC_RECORDINGS, EXPO_NO_TELEMETRY: "1" },
      encoding: "utf8",
    });
    const { locales, _internal } = JSON.parse(made.stdout);
    const { ios, android } = _internal.modResults;
    // Without it an iPhone does not ask for a face, but for the code alone.
    expect(ios.infoPlist.NSFaceIDUsageDescription).toBe(MESSAGES.en["lock.reason"]);
    expect(`${ios.infoPlist.NSMicrophoneUsageDescription}`).toMatch(texts.en);
    expect(`${locales.de.ios.NSMicrophoneUsageDescription}`).toMatch(texts.de);
    expect(android.manifest.manifest["uses-permission"]).toContainEqual({
      $: { "android:name": "android.permission.RECORD_AUDIO", "tools:node": "remove" },
    });
  },
);

it("builds nothing from a wrong setting, and puts package.json back when it is stopped", () => {
  const folder = mkdtempSync(join(tmpdir(), "release-"));
  leftover = folder;
  // The script in a repository of its own, whose tools only pretend.
  const app = join(folder, "repository/apps/mobile");
  const tools = join(folder, "tools");
  for (const made of [join(app, "scripts"), tools]) mkdirSync(made, { recursive: true });
  const script = join(app, "scripts/release.sh");
  copyFileSync(join(__dirname, "../../scripts/release.sh"), script);
  const fake = (path: string, does: string) =>
    writeFileSync(path, `#!/bin/bash\n${does}\n`, { mode: 0o755 });
  fake(join(app, "scripts/build-native.sh"), "true");
  fake(join(tools, "git"), "echo 0");
  fake(join(tools, "pnpm"), "echo changed >package.json; kill -TERM $PPID");
  writeFileSync(join(app, "package.json"), "as it was");
  const key = (path: string, size: number) => {
    writeFileSync(join(folder, path), "0".repeat(size));
    return join(folder, path);
  };
  const good = {
    WS_HUB_URL: "https://hub.example.org",
    WS_HUB_ROOT_KEY: key("root.public", 2593),
    WS_WEB_APP_URL: "https://app.example.org",
    WS_APP_VERSION: "1.0.0",
    WS_APP_BUILD: "1",
  };
  const run = (settings: Partial<typeof good>) =>
    spawnSync("bash", [script, "ios-unsigned", folder], {
      env: { PATH: `${tools}:${PATH}`, NODE_ENV: "test", ...good, ...settings },
      encoding: "utf8",
    });
  expect(run({ WS_APP_BUILD: "" }).stderr).toContain("not set: WS_APP_BUILD\n");
  expect(run({ WS_APP_BUILD: "2100000001" }).stderr).toContain("WS_APP_BUILD has to be");
  const secret = key("root.secret", 65);
  expect(run({ WS_HUB_ROOT_KEY: secret }).stderr).toContain("is not a root.public");
  const inside = key("repository/root.public", 2593);
  expect(run({ WS_HUB_ROOT_KEY: inside }).stderr).toContain("outside the repository");
  expect(run({ WS_WEB_APP_URL: "https://app.example.org:8443" }).stderr).toContain("a port");
  expect(run({}).status).toBe(130);
  expect(readFileSync(join(app, "package.json"), "utf8")).toBe("as it was");
});
