import { SurfaceProvider, useTheme } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import type { ReactNode } from "react";
import { View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useKeyboardCover } from "./keyboard";

/**
 * The actions of a screen pushed over the tabs, at the bottom within thumb
 * reach, on the frame and above the home indicator. The primary action
 * goes last, nearest the thumb. While the keyboard covers the bar of
 * the screen in front, the actions are away and leave their room to what the
 * person types. A bar behind that screen keeps them, with what is open in them.
 */
export function BottomBar({
  children,
  stays = false,
  testID,
}: {
  children: ReactNode;
  /** Whether it rises with the keyboard, since the field the person writes in stands in it. */
  stays?: boolean;
  testID?: string;
}) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const { covered, box, onLayout } = useKeyboardCover();
  const rises = covered > 0;
  const away = useIsFocused() && rises && !stays;
  const side = Math.max(insets.left, insets.right) + theme.layout.gutter;
  return (
    <SurfaceProvider surface="frame">
      <View
        ref={box}
        onLayout={onLayout}
        testID={testID}
        style={{ paddingBottom: covered, backgroundColor: theme.colors.frame }}
      >
        <View
          style={{
            paddingHorizontal: side,
            ...(!away && {
              paddingTop: theme.space.sm,
              paddingBottom:
                (rises ? 0 : insets.bottom) + (rises && stays ? theme.space.sm : theme.space.lg),
            }),
          }}
        >
          <View
            style={{
              width: "100%",
              maxWidth: theme.layout.maxContentWidth,
              alignSelf: "center",
              flexDirection: "row",
              alignItems: stays ? "flex-end" : "center",
              flexWrap: "wrap",
              gap: theme.space.sm,
            }}
          >
            {!away && children}
          </View>
        </View>
      </View>
    </SurfaceProvider>
  );
}
