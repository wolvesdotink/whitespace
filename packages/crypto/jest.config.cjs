// The package is plain TypeScript and the module's glue is plain
// JavaScript, so the tests run in Node with Babel stripping the types and
// turning the modules into CommonJS. Node 24 has WebAssembly, atob and
// crypto.getRandomValues as globals, as browsers do.

/** @type {import('jest').Config["transform"]} */
const transform = {
  "\\.[jt]s$": [
    "babel-jest",
    {
      babelrc: false,
      configFile: false,
      // Babel would compact the large generated glue, and say so each time.
      compact: false,
      presets: ["@babel/preset-typescript"],
      plugins: [
        require.resolve("./test/lazyImport.cjs"),
        "@babel/plugin-transform-modules-commonjs",
      ],
    },
  ],
};

const { run, project } = require("../../jest.machine.cjs");

/** @type {import('jest').Config} */
module.exports = {
  ...run,
  ...project,
  testEnvironment: "node",
  roots: ["<rootDir>/test"],
  // The hub tests need Rust and Postgres: `pnpm test:hub` runs them. The
  // native ones need Rust: `pnpm test:native`.
  testPathIgnorePatterns: [
    "/node_modules/",
    "\\.(hub|node)\\.test\\.ts$",
    "/(native|phone-copy|phone-feed)\\.test\\.ts$",
  ],
  transform,
};
