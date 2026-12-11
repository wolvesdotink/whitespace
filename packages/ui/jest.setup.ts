// The safe area library needs native code. Its mock reports a phone with a
// notch, so tests see real insets.
jest.mock(
  "react-native-safe-area-context",
  () => jest.requireActual("react-native-safe-area-context/jest/mock").default,
);
