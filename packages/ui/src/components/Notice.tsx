import type { ComponentRef, Ref } from "react";
import { type Pressable, View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useTheme } from "../theme/ThemeProvider";
import { PillButton } from "./PillButton";
import { Text } from "./Text";

export type NoticeProps = {
  /** What happened, in plain words, already translated. */
  text: string;
  /** Repeats what the text says, so screen readers skip it. */
  icon?: IconName;
  /**
   * `caption` sets the text at caption size, for a notice beside help text
   * of that size, such as a list of files a picker did not take.
   */
  size?: "body" | "caption";
  /**
   * A way out, such as trying again. `disabled` while it cannot run. `ref`
   * is its button, for a screen that moves focus to it.
   */
  action?: {
    label: string;
    onPress: () => void;
    disabled?: boolean;
    ref?: Ref<ComponentRef<typeof Pressable>>;
  };
  testID?: string;
};

/**
 * A short message inside a panel or on the frame, such as an error after a
 * request failed. Screen readers announce it when it appears. It draws no
 * surface of its own and takes the colours of the one it sits on.
 */
export function Notice({ text, icon = "warning", size = "body", action, testID }: NoticeProps) {
  const theme = useTheme();
  return (
    <View testID={testID} style={{ gap: theme.space.md }}>
      <View style={{ flexDirection: "row", gap: theme.space.sm, alignItems: "flex-start" }}>
        <Icon name={icon} decorative />
        <View style={{ flexShrink: 1 }}>
          <Text role="alert" variant={size}>
            {text}
          </Text>
        </View>
      </View>
      {action !== undefined && (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton {...action} />
        </View>
      )}
    </View>
  );
}
