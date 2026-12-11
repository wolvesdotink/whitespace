/** @type {import('jest').Config} */
module.exports = {
  preset: "jest-expo",
  // Babel must transform React Native, Expo and navigation packages, which ship
  // untranspiled code. pnpm stores them under node_modules/.pnpm/<name>@<version>,
  // so the pattern allows an optional .pnpm/ prefix, as the Expo docs describe.
  // FormatJS packages ship only ES modules.
  transformIgnorePatterns: [
    "node_modules/(?!(?:\\.pnpm/)?(?:(?:jest-)?react-native|@react-native|expo|@expo|react-navigation|@react-navigation|standard-navigation|react-intl|intl-messageformat|@formatjs))",
  ],
};
