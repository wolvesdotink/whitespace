import { IconButton, SurfaceProvider, useTheme } from "@whitespace/ui";
import type { ReactNode } from "react";
import { useIntl } from "react-intl";
import {
  KeyboardAvoidingView,
  Platform,
  ScrollView,
  type ScrollViewProps,
  View,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";

export type ActionScreenProps = {
  children: ReactNode;
  /** Leaves the screen: the arrow above its content, where every screen has it. */
  back?: () => void;
  backDisabled?: boolean;
  /**
   * The screen's actions, at the bottom of the screen within thumb reach.
   * The primary action goes last, nearest the thumb.
   */
  actions?: ReactNode;
  /**
   * Room the screen keeps free at its bottom edge for chrome that floats
   * over it, such as the tab bar, safe area included. The actions sit above it.
   */
  endSpace?: number;
  /** Scroll handling for the content, such as the props that let the tab bar shrink. */
  scroll?: Pick<
    ScrollViewProps,
    | "onScroll"
    | "onScrollBeginDrag"
    | "onScrollEndDrag"
    | "onMomentumScrollEnd"
    | "onLayout"
    | "onContentSizeChange"
    | "scrollEventThrottle"
  >;
  testID?: string;
};

/**
 * A screen with content that scrolls and actions that stay at the bottom,
 * for onboarding and forms. It sits on the frame, keeps inside the safe
 * area, and moves the actions above the keyboard on iOS and Android.
 */
export function ActionScreen({
  children,
  back,
  backDisabled = false,
  actions,
  endSpace = 0,
  scroll,
  testID,
}: ActionScreenProps) {
  const intl = useIntl();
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
        // Android does not shrink an app that draws behind its system bars.
        behavior={Platform.OS === "web" ? undefined : "padding"}
        style={{ flex: 1, backgroundColor: theme.colors.frame }}
      >
        <ScrollView
          {...scroll}
          contentInsetAdjustmentBehavior="never"
          keyboardShouldPersistTaps="handled"
          contentContainerStyle={{
            flexGrow: 1,
            paddingTop: insets.top + theme.layout.gutter,
            // Without a bar of actions the list itself ends above what
            // `endSpace` names, such as the tab bar.
            paddingBottom: (actions === undefined ? endSpace : 0) + theme.layout.gutter,
            paddingHorizontal: side,
          }}
        >
          <View style={{ ...column, gap: theme.space.lg }}>
            {back !== undefined && (
              // In a row: a column would stretch the button and centre its icon.
              <View style={{ flexDirection: "row" }}>
                <IconButton
                  icon="back"
                  label={intl.formatMessage({ id: "common.back" })}
                  onPress={back}
                  disabled={backDisabled}
                />
              </View>
            )}
            {children}
          </View>
        </ScrollView>
        {actions !== undefined && (
          <View
            style={{
              paddingHorizontal: side,
              paddingTop: theme.space.sm,
              paddingBottom: Math.max(insets.bottom, endSpace) + theme.space.lg,
            }}
          >
            <View style={{ ...column, gap: theme.space.sm }}>{actions}</View>
          </View>
        )}
      </KeyboardAvoidingView>
    </SurfaceProvider>
  );
}
