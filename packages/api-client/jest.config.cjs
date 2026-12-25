// The client is plain TypeScript with no React Native code, so the tests run
// in Node with Babel stripping the types. The client uses only web platform
// APIs, which Node 24 has as globals.

const { run, project } = require("../../jest.machine.cjs");

/** @type {import('jest').Config} */
module.exports = {
  ...run,
  ...project,
  testEnvironment: "node",
  roots: ["<rootDir>/test"],
  transform: {
    "\\.ts$": [
      "babel-jest",
      {
        babelrc: false,
        configFile: false,
        presets: ["@babel/preset-typescript"],
        plugins: ["@babel/plugin-transform-modules-commonjs"],
      },
    ],
  },
};
