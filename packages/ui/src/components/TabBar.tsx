import { View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useTheme } from "../theme/ThemeProvider";
import { Panel } from "./Panel";
import { SegmentedControl, type SegmentedControlProps, type SegmentItem } from "./SegmentedControl";

export type TabBarItem = SegmentItem;
export type TabBarProps = SegmentedControlProps & { bottomInset?: number };

/** Keep the tab strip above the home indicator. */
export function TabBar({ bottomInset, testID, ...props }: TabBarProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  return (
    <View
      testID={testID}
      style={{
        backgroundColor: theme.colors.frame,
        paddingHorizontal: theme.layout.gutter,
        paddingBottom: (bottomInset ?? insets.bottom) + theme.space.sm,
      }}
    >
      <View style={{ width: "100%", maxWidth: theme.layout.maxContentWidth, alignSelf: "center" }}>
        <Panel padding="sm">
          <SegmentedControl
            {...props}
            {...(testID !== undefined && { testID: `${testID}-segments` })}
          />
        </Panel>
      </View>
    </View>
  );
}
