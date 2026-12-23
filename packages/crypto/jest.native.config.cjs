// Runs the unit tests of the client core a second time, against the native
// library of the phone app, with the bindings the app ships. Node loads the
// library through @ubjs/node in place of the React Native player. It needs
// Rust, and DATABASE_URL for the hub: `pnpm test:native` builds the library first.

const base = require("./jest.config.cjs");

/** @type {import('jest').Config} */
module.exports = {
  testEnvironment: "node",
  roots: ["<rootDir>/test"],
  testPathIgnorePatterns: [
    "/node_modules/",
    // Of the hub tests only the one about conversations: their messenger has
    // no other test over this binding.
    "/(?!messages)[^/]*\\.hub\\.test\\.ts$",
    "\\.node\\.test\\.ts$",
    // load.test.ts is about WebAssembly, hub.test.ts about the test hub, and
    // keys.test.ts about the plain stored form, in whose place
    // native.test.ts checks the sealed one.
    "/(load|keys|hub)\\.test\\.ts$",
  ],
  transform: base.transform,
  // The first run compiles the hub.
  testTimeout: 600000,
  moduleNameMapper: {
    "/(load|loadMessenger)\\.ts$": "<rootDir>/src/$1.native.ts",
    "^@ubjs/react-native$": "<rootDir>/test/nodePlayer.ts",
  },
};
