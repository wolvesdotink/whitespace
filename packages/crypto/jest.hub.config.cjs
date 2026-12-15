// The end-to-end tests against a hub that the test starts with
// `cargo run -p ws-api --example test_hub`. They need Rust, and
// DATABASE_URL naming a Postgres server where the hub may create and drop
// a database.

const base = require("./jest.config.cjs");

/** @type {import('jest').Config} */
module.exports = {
  testEnvironment: "node",
  roots: ["<rootDir>/test"],
  testMatch: ["**/*.hub.test.ts"],
  transform: base.transform,
  // The first run compiles the hub.
  testTimeout: 600000,
};
