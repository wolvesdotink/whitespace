import { SurfaceProvider, useTheme } from "@whitespace/ui";
import type { ReactNode } from "react";
import { KeyboardAvoidingView, Platform, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

/**
 * The actions of a screen pushed over the tabs, at the bottom within thumb
 * reach, on the frame and above the home indicator. The primary action
 * goes last, nearest the thumb.
 */
export function BottomBar({ children, testID }: { children: ReactNode; testID?: string }) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const side = Math.max(insets.left, insets.right) + theme.layout.gutter;
  return (
    <SurfaceProvider surface="frame">
      <KeyboardAvoidingView
        testID={testID}
        // iOS lays the keyboard over the screen; Android makes the screen smaller.
        behavior={Platform.OS === "ios" ? "padding" : undefined}
        style={{
          backgroundColor: theme.colors.frame,
          paddingHorizontal: side,
          paddingTop: theme.space.sm,
          paddingBottom: insets.bottom + theme.space.lg,
        }}
      >
        <View
          style={{
            width: "100%",
            maxWidth: theme.layout.maxContentWidth,
            alignSelf: "center",
            flexDirection: "row",
            alignItems: "center",
            flexWrap: "wrap",
            gap: theme.space.sm,
          }}
        >
          {children}
        </View>
      </KeyboardAvoidingView>
    </SurfaceProvider>
  );
}
