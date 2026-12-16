import { SurfaceProvider, useTheme } from "@whitespace/ui";
import type { ReactNode } from "react";
import { KeyboardAvoidingView, Platform, ScrollView, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

export type ActionScreenProps = {
  children: ReactNode;
  /**
   * The screen's actions, at the bottom of the screen within thumb reach.
   * The primary action goes last, nearest the thumb.
   */
  actions?: ReactNode;
  testID?: string;
};

/**
 * A screen with content that scrolls and actions that stay at the bottom,
 * for onboarding and forms. It sits on the frame, keeps inside the safe
 * area, and moves the actions above the keyboard on iOS.
 */
export function ActionScreen({ children, actions, testID }: ActionScreenProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const side = Math.max(insets.left, insets.right) + theme.layout.gutter;
  const column = {
    width: "100%",
    maxWidth: theme.layout.maxContentWidth,
    alignSelf: "center",
  } as const;
  return (
    <SurfaceProvider surface="frame">
      <KeyboardAvoidingView
        testID={testID}
        behavior={Platform.OS === "ios" ? "padding" : undefined}
        style={{ flex: 1, backgroundColor: theme.colors.frame }}
      >
        <ScrollView
          contentInsetAdjustmentBehavior="never"
          keyboardShouldPersistTaps="handled"
          contentContainerStyle={{
            flexGrow: 1,
            paddingTop: insets.top + theme.layout.gutter,
            paddingBottom: theme.layout.gutter,
            paddingHorizontal: side,
          }}
        >
          <View style={{ ...column, gap: theme.space.lg }}>{children}</View>
        </ScrollView>
        {actions !== undefined && (
          <View
            style={{
              paddingHorizontal: side,
              paddingTop: theme.space.sm,
              paddingBottom: insets.bottom + theme.space.lg,
            }}
          >
            <View style={{ ...column, gap: theme.space.sm }}>{actions}</View>
          </View>
        )}
      </KeyboardAvoidingView>
    </SurfaceProvider>
  );
}
