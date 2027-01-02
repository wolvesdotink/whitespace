// react-native-svg reads image assets through React Native's asset registry
// on the web. Metro provides it in the app, and the web preset does not. The
// app's SVGs draw no image assets, so an empty registry serves.
jest.mock("@react-native/assets-registry/registry", () => ({ getAssetByID: () => undefined }), {
  virtual: true,
});

// jsdom has no ResizeObserver, which react-native-web uses for onLayout. The
// DOM in tests has no layout, so an observer that never reports serves.
globalThis.ResizeObserver ??= class {
  observe() {}
  unobserve() {}
  disconnect() {}
};

// jsdom has no TextEncoder or TextDecoder, which the API client and the
// client core use. Node's are the same classes the browsers ship.
const { TextDecoder, TextEncoder } = require("node:util") as typeof import("node:util");
globalThis.TextEncoder ??= TextEncoder as unknown as typeof globalThis.TextEncoder;
globalThis.TextDecoder ??= TextDecoder as unknown as typeof globalThis.TextDecoder;

// Jest runs no `import()` of the web build, with which it loads the words. The
// phone's words come from the bundle. The browser suite tests the loading.
jest.mock("./src/i18n/words", () => jest.requireActual("./src/i18n/words.native"));
