// Babel must transform React Native and Expo packages, which ship untranspiled
// code. The react-native and @expo prefixes also cover react-native-svg,
// react-native-safe-area-context, react-native-web and @expo-google-fonts.
// pnpm stores packages under node_modules/.pnpm/<name>@<version>, so the
// pattern allows an optional .pnpm/ prefix. See apps/mobile/jest.config.js.
const transformIgnorePatterns = [
  "node_modules/(?!(?:\\.pnpm/)?(?:(?:jest-)?react-native|@react-native|expo|@expo))",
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
      testPathIgnorePatterns: ["/node_modules/", "\\.web\\.test\\.tsx?$"],
    },
    {
      // Tests named *.web.test.tsx run with react-native-web in a DOM, for
      // what only the web build does, such as keyboard focus.
      ...project,
      displayName: "web",
      preset: "jest-expo/web",
      setupFiles: ["./jest.setup.ts"],
      transformIgnorePatterns,
      testMatch: ["**/__tests__/**/*.web.test.ts?(x)"],
    },
  ],
};
