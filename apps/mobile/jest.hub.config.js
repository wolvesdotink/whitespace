// The flow test against a hub that the test starts with
// `cargo run -p ws-api --example test_hub`, as in packages/crypto. It needs
// Rust, and DATABASE_URL naming a Postgres server where the hub may create
// and drop a database.

const base = require("./jest.config.js");

const native = base.projects.find((project) => project.displayName === "native");

/** @type {import('jest').Config} */
module.exports = {
  ...native,
  displayName: "hub",
  testPathIgnorePatterns: ["/node_modules/"],
  testMatch: ["**/__tests__/**/*.hub.test.ts?(x)"],
  // The first run compiles the hub.
  testTimeout: 600000,
  // Each file starts a hub of its own. One file at a time keeps one hub
  // and one test renderer in memory, and the compile runs once.
  maxWorkers: 1,
  // expo-router's renderRouter turns on fake timers. fake-indexeddb runs its
  // transactions on setImmediate, so that one stays real, or the keys never
  // load while the router renders.
  fakeTimers: { doNotFake: ["setImmediate"] },
};
