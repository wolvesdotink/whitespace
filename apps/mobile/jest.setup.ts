// jest-expo's stand-in for a native view drops its children, so the glass
// view of the design system becomes a plain View here. Glass is unavailable,
// as on Android, the web and older iOS. packages/ui tests the glass path.
jest.mock("expo-glass-effect", () => {
  const { View } = jest.requireActual("react-native");
  return {
    GlassView: View,
    GlassContainer: View,
    isLiquidGlassAvailable: () => false,
    isGlassEffectAPIAvailable: () => true,
  };
});
