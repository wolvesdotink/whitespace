import { Image } from "expo-image";
import type { ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { dominantColorOf, type OverlayChoice, overlayFor } from "../overlay";
import { partID } from "../test-id";
import { useTheme } from "../theme/ThemeProvider";
import { MEDIA_ASPECT_RATIOS, nearestAspect } from "../tokens/media";

export type MediaCardProps = {
  /** The image address. Leave it out to show only the placeholder. */
  uri?: string;
  /**
   * The image's width divided by its height. The card clamps it to the
   * nearest ratio in `MEDIA_ASPECT_RATIOS`, and the image fills the card.
   */
  aspectRatio: number;
  /**
   * The image's dominant colour as `#RRGGBB`, from the server. It fills the
   * card while the image loads. Any other value shows `MEDIA_FALLBACK_COLOR`.
   */
  dominantColor: string;
  /** The image's relative luminance from 0 to 1, from the server, if known. */
  luminance?: number;
  /** Describes the photo for screen readers, already translated. */
  label: string;
  /**
   * Content for the top and bottom edges, usually pills. Each is a function
   * of the overlay the card chose for this photo, so pills and text use a
   * scrim and a text colour that stay readable on it.
   */
  top?: (overlay: OverlayChoice) => ReactNode;
  bottom?: (overlay: OverlayChoice) => ReactNode;
  testID?: string;
};

/**
 * A full-bleed photo with rounded corners and room for pills on top. It holds
 * no counts and no buttons that ask for a reaction.
 */
export function MediaCard({
  uri,
  aspectRatio,
  dominantColor,
  luminance,
  label,
  top,
  bottom,
  testID,
}: MediaCardProps) {
  const theme = useTheme();
  const overlay = overlayFor({
    dominantColor,
    ...(luminance !== undefined && { luminance }),
  });
  const aspect = nearestAspect(aspectRatio);
  const edge = {
    position: "absolute",
    start: 0,
    end: 0,
    padding: theme.space.md,
    flexDirection: "row",
    flexWrap: "wrap",
    gap: theme.space.xs,
  } as const;
  return (
    <View testID={testID} style={{ width: "100%", aspectRatio: MEDIA_ASPECT_RATIOS[aspect] }}>
      {/* The photo layer clips to the radius. The overlays are its siblings,
          so text never sits in a box that clips. */}
      <View
        {...partID(testID, "photo")}
        accessible
        role="img"
        aria-label={label}
        style={[
          StyleSheet.absoluteFill,
          {
            borderRadius: theme.radius.card,
            overflow: "hidden",
            backgroundColor: dominantColorOf(dominantColor),
          },
        ]}
      >
        {uri !== undefined && uri !== "" && (
          <Image
            source={{ uri }}
            accessible={false}
            contentFit="cover"
            transition={null}
            style={StyleSheet.absoluteFill}
          />
        )}
      </View>
      {top !== undefined && (
        <View {...partID(testID, "top")} style={{ ...edge, top: 0 }}>
          {top(overlay)}
        </View>
      )}
      {bottom !== undefined && (
        <View {...partID(testID, "bottom")} style={{ ...edge, bottom: 0 }}>
          {bottom(overlay)}
        </View>
      )}
    </View>
  );
}
