// The logic of the admin app with cases of its own: pure functions, so no
// DOM. What only the browser shows is in e2e/. Babel transforms the FormatJS
// packages, which ship only ES modules, as in apps/mobile/jest.config.js.
const { run, project } = require("../../jest.machine.cjs");

/** @type {import('jest').Config} */
module.exports = {
  ...run,
  ...project,
  preset: "jest-expo/web",
  testEnvironment: "node",
  testPathIgnorePatterns: ["/node_modules/", "/e2e/"],
  transformIgnorePatterns: [
    "node_modules/(?!(?:\\.pnpm/)?(?:(?:jest-)?react-native|@react-native|expo|@expo|react-intl|intl-messageformat|@formatjs))",
  ],
};
