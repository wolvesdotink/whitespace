// The safe area library needs native code. Its mock reports a phone with a
// notch, so tests see real insets.
jest.mock(
  "react-native-safe-area-context",
  () => jest.requireActual("react-native-safe-area-context/jest/mock").default,
);

// jest-expo's stand-in for a native view drops its children, so the glass
// view becomes a plain View here, with its props kept for the tests to read.
// Glass starts out unavailable, as on Android, the web and older iOS. Tests
// of the glass path switch it on.
jest.mock("expo-glass-effect", () => {
  const { View } = jest.requireActual("react-native");
  return {
    GlassView: View,
    GlassContainer: View,
    isLiquidGlassAvailable: jest.fn(() => false),
    isGlassEffectAPIAvailable: jest.fn(() => true),
  };
});
