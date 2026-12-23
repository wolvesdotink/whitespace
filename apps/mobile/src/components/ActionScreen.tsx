import { IconButton, SurfaceProvider, useTheme } from "@whitespace/ui";
import type { ComponentRef, ReactNode, Ref } from "react";
import { useIntl } from "react-intl";
import { type ScrollView, type ScrollViewProps, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { FieldScroll, useKeyboardCover } from "./keyboard";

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
  > & { readonly ref?: Ref<ComponentRef<typeof ScrollView>> };
  testID?: string;
};

/**
 * A screen with content that scrolls and actions that stay at the bottom,
 * for onboarding and forms. It sits on the frame, keeps inside the safe
 * area, and moves the actions above the keyboard on iOS and Android. Actions
 * with no room left there, such as a question with a field, scroll too.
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
  const { covered, box, onLayout } = useKeyboardCover();
  const side = Math.max(insets.left, insets.right) + theme.layout.gutter;
  const column = {
    width: "100%",
    maxWidth: theme.layout.maxContentWidth,
    alignSelf: "center",
  } as const;
  return (
    <SurfaceProvider surface="frame">
      <View
        ref={box}
        onLayout={onLayout}
        testID={testID}
        style={{ flex: 1, paddingBottom: covered, backgroundColor: theme.colors.frame }}
      >
        <FieldScroll
          {...scroll}
          // It takes what the actions leave, so they shrink only when nothing is left.
          style={{ flexBasis: 0 }}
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
        </FieldScroll>
        {actions !== undefined && (
          <FieldScroll
            alwaysBounceVertical={false}
            // A tap on the status bar goes to the content above.
            scrollsToTop={false}
            style={{ flexGrow: 0 }}
            contentContainerStyle={{
              paddingHorizontal: side,
              paddingTop: theme.space.sm,
              paddingBottom: Math.max(insets.bottom, endSpace) + theme.space.lg,
            }}
          >
            <View style={{ ...column, gap: theme.space.sm }}>{actions}</View>
          </FieldScroll>
        )}
      </View>
    </SurfaceProvider>
  );
}
