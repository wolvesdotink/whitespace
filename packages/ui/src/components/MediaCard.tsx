import { Image } from "expo-image";
import type { ReactNode } from "react";
import { StyleSheet, View } from "react-native";
import { dominantColorOf, type OverlayChoice, overlayFor } from "../overlay";
import { partID } from "../test-id";
import { useTheme } from "../theme/ThemeProvider";
import { MEDIA_ASPECT_RATIOS, MEDIA_OVERLAY_LINES, nearestAspect } from "../tokens/media";
import { OverlayLines } from "./overlay-lines";
import { Panel } from "./Panel";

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
   * Short pills for the top and bottom edges of the photo. Each is a function
   * of the overlay the card chose for this photo, so pills use a scrim and a
   * text colour that stay readable on it. Each edge takes at most half the
   * card and one row, and a pill's text truncates to `MEDIA_OVERLAY_LINES`.
   * Put text of any length in `caption`.
   */
  top?: (overlay: OverlayChoice) => ReactNode;
  bottom?: (overlay: OverlayChoice) => ReactNode;
  /**
   * Content below the photo, such as a caption. It is never truncated: it
   * wraps and makes the card taller.
   */
  caption?: ReactNode;
  testID?: string;
};

/**
 * A photo inset in a panel, with room for pills on its top and bottom edges
 * and an optional caption below. The photo's corners run parallel to the
 * panel's. It holds no counts and no buttons that ask for a reaction.
 */
export function MediaCard({
  uri,
  aspectRatio,
  dominantColor,
  luminance,
  label,
  top,
  bottom,
  caption,
  testID,
}: MediaCardProps) {
  const theme = useTheme();
  const overlay = overlayFor({
    dominantColor,
    ...(luminance !== undefined && { luminance }),
  });
  const aspect = nearestAspect(aspectRatio);
  // The card's height is fixed by its ratio, and grows with nothing inside.
  // Each edge takes one row and at most half the card, so the two edges never
  // overlap and never leave the card. Pills truncate to MEDIA_OVERLAY_LINES
  // and keep their full text for screen readers, so the clip only guards
  // against text sizes beyond the largest system setting.
  const edge = {
    position: "absolute",
    start: 0,
    end: 0,
    maxHeight: "50%",
    overflow: "hidden",
    padding: theme.space.md,
    flexDirection: "row",
    flexWrap: "nowrap",
    gap: theme.space.xs,
  } as const;
  return (
    <Panel padding="sm" {...(testID !== undefined && { testID })}>
      <View
        {...partID(testID, "media")}
        style={{ width: "100%", aspectRatio: MEDIA_ASPECT_RATIOS[aspect] }}
      >
        {/* The photo layer clips to the radius. The overlays are its siblings,
            so pills do not clip at the rounded corners. */}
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
        <OverlayLines.Provider value={MEDIA_OVERLAY_LINES}>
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
        </OverlayLines.Provider>
      </View>
      {caption !== undefined && (
        <View
          {...partID(testID, "caption")}
          style={{
            paddingHorizontal: theme.space.lg,
            paddingTop: theme.space.xs,
            paddingBottom: theme.space.lg,
            gap: theme.space.xs,
          }}
        >
          {caption}
        </View>
      )}
    </Panel>
  );
}
