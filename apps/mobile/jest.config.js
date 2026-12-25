// Babel must transform React Native, Expo and navigation packages, which ship
// untranspiled code. pnpm stores them under node_modules/.pnpm/<name>@<version>,
// so the pattern allows an optional .pnpm/ prefix, as the Expo docs describe.
// FormatJS packages ship only ES modules.
const transformIgnorePatterns = [
  "node_modules/(?!(?:\\.pnpm/)?(?:(?:jest-)?react-native|@react-native|expo|@expo|react-navigation|@react-navigation|standard-navigation|react-intl|intl-messageformat|@formatjs))",
];

const { run, project } = require("../../jest.machine.cjs");

/** @type {import('jest').Config} */
module.exports = {
  ...run,
  projects: [
    {
      ...project,
      displayName: "native",
      preset: "jest-expo",
      setupFiles: ["./jest.setup.ts"],
      transformIgnorePatterns,
      // Tests named *.hub.test.tsx need a running hub: see jest.hub.config.js.
      testPathIgnorePatterns: ["/node_modules/", "\\.web\\.test\\.tsx?$", "\\.hub\\.test\\.tsx?$"],
    },
    {
      // Tests named *.web.test.tsx run the web build with react-native-web in
      // a DOM, for what only the web build does, such as tab panels.
      ...project,
      displayName: "web",
      preset: "jest-expo/web",
      setupFiles: ["./jest.web.setup.ts"],
      transformIgnorePatterns,
      testMatch: ["**/__tests__/**/*.web.test.ts?(x)"],
    },
  ],
};
