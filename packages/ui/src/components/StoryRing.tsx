import { Pressable, View } from "react-native";
import { Icon } from "../icons/Icon";
import { partID } from "../test-id";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { SURFACES } from "../tokens/colors";
import { Avatar } from "./Avatar";
import { Text } from "./Text";

/**
 * `unopened`: a live story the viewer has not opened, with a thick ring.
 * `opened`: a live story the viewer has opened, with a thin ring.
 * `none`: no live story, with no ring, as on "your story" before you post one.
 */
export type StoryState = "unopened" | "opened" | "none";

export type StoryRingProps = {
  /** The display name under the preview. It truncates to one line. */
  name: string;
  /** The avatar image. Leave it out for the initials fallback. */
  uri?: string;
  /**
   * The name the avatar fallback takes its initials from, when it differs
   * from the label under it, as on "your story". An empty string shows a
   * person icon. Defaults to `name`.
   */
  avatarName?: string;
  state: StoryState;
  /**
   * What screen readers announce, already translated. It must hold the full
   * name, because the visible one may be cut off, and say whether the story
   * is new: the ring shows that only visually.
   */
  label: string;
  onPress: () => void;
  /** Shows a round add badge, for "your story". */
  badge?: "add";
  featured?: boolean;
  testID?: string;
};

/**
 * A rounded story preview: the avatar in a ring, with the name below. The ring
 * shows opened and unopened state by its thickness, so it does not depend on
 * colour alone.
 */
export function StoryRing({
  name,
  uri,
  avatarName = name,
  state,
  label,
  onPress,
  badge,
  featured = false,
  testID,
}: StoryRingProps) {
  const theme = useTheme();
  const surface = useSurface();
  const { unopened, opened, gap, badge: badgeSize, itemWidth } = theme.storyRing;
  const ringWidth = state === "unopened" ? unopened : state === "opened" ? opened : 0;
  // The padding makes up for a thinner ring, so every preview has the same size.
  const padding = gap + unopened - ringWidth;
  return (
    <Pressable
      testID={testID}
      role="button"
      aria-label={label}
      onPress={onPress}
      style={({ pressed }) => ({
        width: itemWidth,
        minHeight: theme.touch.min,
        alignItems: "center",
        gap: theme.space.xs,
        paddingVertical: theme.space.xs,
        borderRadius: theme.radius.card,
        backgroundColor: pressed ? surface.pressed : undefined,
      })}
    >
      <View
        {...partID(testID, "ring")}
        style={{
          borderRadius: theme.radius.thumbnail + gap + unopened,
          marginVertical: featured ? 0 : (theme.avatarSize.featured - theme.avatarSize.story) / 2,
          borderWidth: ringWidth,
          borderColor: state === "unopened" ? surface.foreground : surface.muted,
          padding,
        }}
      >
        <Avatar
          name={avatarName}
          size={featured ? "featured" : "story"}
          {...partID(testID, "thumbnail")}
          {...(uri !== undefined && { uri })}
        />
        {badge === "add" && (
          <View
            {...partID(testID, "badge")}
            style={{
              position: "absolute",
              bottom: 0,
              end: 0,
              width: badgeSize,
              height: badgeSize,
              borderRadius: theme.radius.pill,
              borderWidth: theme.borderWidth.thin,
              borderColor: surface.background,
              backgroundColor: surface.foreground,
              alignItems: "center",
              justifyContent: "center",
            }}
          >
            {/* The badge inverts the surface: its foreground behind, its background in front. */}
            <Icon name="add" size="small" color={SURFACES[surface.surface].background} decorative />
          </View>
        )}
      </View>
      {/* The name truncates to one line so the row keeps its height. Screen
          readers get the full name from the label. */}
      <Text variant="caption" align="center" numberOfLines={1} aria-hidden>
        {name}
      </Text>
    </Pressable>
  );
}
