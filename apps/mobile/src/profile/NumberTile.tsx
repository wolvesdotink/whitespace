import {
  type LinkTarget,
  linkPressable,
  SpokenSpace,
  Text,
  useSurface,
  useTheme,
} from "@whitespace/ui";
import { useIntl } from "react-intl";
import { Platform, Pressable } from "react-native";

/**
 * One of the account's own numbers, which only its owner sees, and the way to
 * the list behind it. The list stays in reach while the number is not there.
 */
export function NumberTile({
  value,
  label,
  link,
}: {
  value: number | null;
  label: string;
  link: { role: "link" } & LinkTarget;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const surface = useSurface();
  const number = value === null ? null : intl.formatNumber(value);
  return (
    <Pressable
      {...linkPressable(link)}
      // A browser reads the two texts itself. A phone would pause between them.
      {...(Platform.OS !== "web" && number !== null && { "aria-label": `${number} ${label}` })}
      style={({ pressed }) => ({
        flexGrow: 1,
        flexShrink: 1,
        flexBasis: theme.space.xxl * 3,
        minHeight: theme.touch.control,
        justifyContent: "flex-end",
        paddingHorizontal: theme.space.lg,
        paddingVertical: theme.space.md,
        borderRadius: theme.radius.card,
        backgroundColor: pressed ? surface.pressed : surface.control,
      })}
    >
      {number !== null && <Text variant="headline">{number}</Text>}
      <SpokenSpace />
      <Text variant="caption" tone="muted">
        {label}
      </Text>
    </Pressable>
  );
}
