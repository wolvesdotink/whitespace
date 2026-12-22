// Runs the unit tests of the client core a second time, against the native
// library of the phone app, with the bindings the app ships. Node loads the
// library through @ubjs/node in place of the React Native player. It needs
// Rust: `pnpm test:native` builds the library first.

const base = require("./jest.config.cjs");

/** @type {import('jest').Config} */
module.exports = {
  testEnvironment: "node",
  roots: ["<rootDir>/test"],
  testPathIgnorePatterns: [
    "/node_modules/",
    "\\.hub\\.test\\.ts$",
    // load.test.ts is about WebAssembly, hub.test.ts about the test hub, and
    // keys.test.ts about the plain stored form, in whose place
    // native.test.ts checks the sealed one.
    "/(load|keys|hub)\\.test\\.ts$",
  ],
  transform: base.transform,
  moduleNameMapper: {
    "/load\\.ts$": "<rootDir>/src/load.native.ts",
    "^@ubjs/react-native$": "<rootDir>/test/nodePlayer.ts",
  },
};
