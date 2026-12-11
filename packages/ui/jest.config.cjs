/** @type {import('jest').Config} */
module.exports = {
  preset: "jest-expo",
  setupFiles: ["./jest.setup.ts"],
  // Babel must transform React Native and Expo packages, which ship untranspiled
  // code. The react-native and @expo prefixes also cover react-native-svg,
  // react-native-safe-area-context and @expo-google-fonts. pnpm stores packages
  // under node_modules/.pnpm/<name>@<version>, so the pattern allows an optional
  // .pnpm/ prefix. See apps/mobile/jest.config.js.
  transformIgnorePatterns: [
    "node_modules/(?!(?:\\.pnpm/)?(?:(?:jest-)?react-native|@react-native|expo|@expo))",
  ],
};
