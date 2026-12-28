// jest-expo's stand-in for a native view drops its children, so the glass
// view of the design system becomes a plain View here. Glass is unavailable,
// as on Android, the web and older iOS. packages/ui tests the glass path.
jest.mock("expo-glass-effect", () => {
  const { View } = require("react-native");
  return {
    GlassView: View,
    GlassContainer: View,
    isLiquidGlassAvailable: () => false,
    isGlassEffectAPIAvailable: () => true,
  };
});

// Node has no player for the native client core. The tests bring a session
// environment of their own; packages/crypto tests the device's store.
jest.mock("@whitespace/crypto/device-store", () => ({ deviceStore: jest.fn() }));
jest.mock("@whitespace/crypto/phone-feed", () => ({ feedPhone: jest.fn(), mostLines: jest.fn() }));
