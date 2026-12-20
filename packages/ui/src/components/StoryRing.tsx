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
  /**
   * Marks the preview as the way to add a story, for "your story". Without a
   * photo the tile shows the add icon itself. With one, a small add badge
   * sits on its corner.
   */
  add?: boolean;
  testID?: string;
};

/**
 * A story preview: a rounded square in a ring, with the name below. The ring
 * shows opened and unopened state by its thickness, so it does not depend on
 * colour alone.
 *
 * The name is the button. The picture above it opens the same, for the
 * finger only: hidden from assistive technology and out of the Tab order.
 * Inside the button the picture's initials would be visible text that its
 * name lacks (WCAG 2.5.3, label in name), as in `BylineView` of the app.
 */
export function StoryRing({
  name,
  uri,
  avatarName = name,
  state,
  label,
  onPress,
  add = false,
  testID,
}: StoryRingProps) {
  const theme = useTheme();
  const surface = useSurface();
  const { unopened, opened, gap, badge: badgeSize, itemWidth } = theme.storyRing;
  const ringWidth = state === "unopened" ? unopened : state === "opened" ? opened : 0;
  // The padding makes up for a thinner ring, so every preview has the same size.
  const padding = gap + unopened - ringWidth;
  const hasPhoto = uri !== undefined && uri !== "";
  const size = theme.avatarSize.story;
  return (
    <View style={{ width: itemWidth, alignItems: "center", paddingTop: theme.space.xs }}>
      <Pressable onPress={onPress} accessible={false} aria-hidden focusable={false} tabIndex={-1}>
        <View
          {...partID(testID, "ring")}
          style={{
            borderRadius: theme.radius.thumbnail + gap + unopened,
            borderWidth: ringWidth,
            borderColor: state === "unopened" ? surface.foreground : surface.muted,
            padding,
          }}
        >
          {add && !hasPhoto ? (
            // Without a photo, "your story" is the add action itself: a quiet
            // tile with the add icon, and no badge on top of it.
            <View
              {...partID(testID, "thumbnail")}
              style={{
                width: size,
                height: size,
                borderRadius: theme.radius.thumbnail,
                backgroundColor: surface.pressed,
                alignItems: "center",
                justifyContent: "center",
              }}
            >
              <Icon name="add" decorative />
            </View>
          ) : (
            <Avatar
              name={avatarName}
              size="story"
              {...partID(testID, "thumbnail")}
              {...(hasPhoto && { uri })}
            />
          )}
          {add && hasPhoto && (
            <View
              {...partID(testID, "badge")}
              style={{
                position: "absolute",
                bottom: 0,
                end: 0,
                width: badgeSize,
                height: badgeSize,
                borderRadius: theme.radius.pill,
                backgroundColor: surface.foreground,
                alignItems: "center",
                justifyContent: "center",
              }}
            >
              {/* The badge inverts the surface: its foreground behind, its background in front. */}
              <Icon
                name="add"
                size="small"
                color={SURFACES[surface.surface].background}
                decorative
              />
            </View>
          )}
        </View>
      </Pressable>
      <Pressable
        testID={testID}
        role="button"
        aria-label={label}
        onPress={onPress}
        style={({ pressed }) => ({
          width: itemWidth,
          minHeight: theme.touch.min,
          justifyContent: "center",
          paddingHorizontal: theme.space.xs,
          borderRadius: theme.radius.pill,
          backgroundColor: pressed ? surface.pressed : undefined,
        })}
      >
        {/* The name truncates to one line so the row keeps its height. Screen
            readers get the full name from the label. */}
        <Text variant="caption" align="center" numberOfLines={1}>
          {name}
        </Text>
      </Pressable>
    </View>
  );
}
