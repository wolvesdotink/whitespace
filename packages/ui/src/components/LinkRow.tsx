import { Children, Fragment, isValidElement, type ReactNode } from "react";
import { Platform, Pressable, useWindowDimensions, View } from "react-native";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { type LinkTarget, linkPressable } from "./link";
import { Mark } from "./Mark";
import { Panel } from "./Panel";
import { SpokenSpace } from "./SpokenSpace";
import { Text } from "./Text";

export type LinkRowProps = {
  /** Repeats what the title says, so screen readers skip it. */
  icon: IconName;
  /** Where the row leads, already translated, like every text here. */
  title: string;
  /** What a person finds there, in one sentence. */
  body?: string;
  /** Draws a dot on the icon: something is new there. `title` must say it too. */
  mark?: boolean;
  disabled?: boolean;
  testID?: string;
} & (({ role: "link" } & LinkTarget) | { role?: "button"; onPress: () => void });

/**
 * One line that leads somewhere: an icon on a tile, a title, what is there and
 * an arrow. All of it is one target. On a phone its name is the title,
 * and the sentence under it is the hint. In a browser the name holds both: who
 * speaks to the computer says the words they see.
 */
export function LinkRow(props: LinkRowProps) {
  const { icon, title, body, mark = false, disabled = false, testID } = props;
  const theme = useTheme();
  const surface = useSurface();
  const web = Platform.OS === "web";
  return (
    <Pressable
      testID={testID}
      {...(body !== undefined && !web && { accessibilityHint: body })}
      {...(props.role === "link"
        ? linkPressable(props)
        : { role: "button" as const, onPress: props.onPress })}
      {...(!web && { "aria-label": title })}
      aria-disabled={disabled}
      disabled={disabled}
      style={({ pressed }) => ({
        flexDirection: "row",
        alignItems: "center",
        gap: theme.space.md,
        minHeight: theme.touch.min,
        padding: theme.space.sm,
        borderRadius: theme.radius.card,
        backgroundColor: pressed ? surface.pressed : undefined,
      })}
    >
      <IconTile icon={icon} mark={mark} />
      <View style={{ flex: 1, minWidth: 0 }}>
        <Text variant="label" tone={disabled ? "muted" : "default"}>
          {title}
        </Text>
        {body !== undefined && (
          <>
            <SpokenSpace />
            <Text variant="caption" tone="muted">
              {body}
            </Text>
          </>
        )}
      </View>
      <Icon name="forward" size="small" decorative />
    </Pressable>
  );
}

/** The least width, in text of the usual size, that has room for a tile beside the words. */
const WITH_TILE = 300;

/**
 * The tile behind an icon at the start of a row. The words beside it say what
 * it means, so where they would break inside a word it gives them its room,
 * unless it carries the dot for something new.
 */
export function IconTile({ icon, mark = false }: { icon: IconName; mark?: boolean }) {
  const theme = useTheme();
  const surface = useSurface();
  const { width, fontScale } = useWindowDimensions();
  if (width / fontScale < WITH_TILE && !mark) return null;
  return (
    <View
      style={{
        width: theme.rowTile.size,
        height: theme.rowTile.size,
        borderRadius: theme.rowTile.radius,
        alignItems: "center",
        justifyContent: "center",
        backgroundColor: surface.control,
      }}
    >
      <View>
        <Icon name={icon} decorative />
        {mark && <Mark />}
      </View>
    </View>
  );
}

/** Rows that belong together, on one panel. It draws nothing without rows. */
export function RowGroup({ children, testID }: { children: ReactNode; testID?: string }) {
  const rows = Children.toArray(children).filter(isValidElement);
  if (rows.length === 0) return null;
  return (
    <Panel padding="sm" gap="none" {...(testID !== undefined && { testID })}>
      {rows.map((row) => (
        <Fragment key={row.key}>{row}</Fragment>
      ))}
    </Panel>
  );
}
