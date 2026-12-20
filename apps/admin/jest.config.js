// The logic of the admin app with cases of its own: pure functions, so no
// DOM. What only the browser shows is in e2e/.
/** @type {import('jest').Config} */
module.exports = {
  preset: "jest-expo/web",
  testEnvironment: "node",
  testPathIgnorePatterns: ["/node_modules/", "/e2e/"],
};
