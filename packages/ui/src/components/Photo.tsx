import { Image } from "expo-image";
import { type ComponentRef, useMemo, useRef } from "react";
import { AccessibilityInfo, Platform, StyleSheet, View } from "react-native";
import { bmpDataUri, decodeBlurhash } from "../blurhash";
import { partID } from "../test-id";
import { useSurface } from "../theme/surface";
import { useTheme } from "../theme/ThemeProvider";
import { PHOTO_PLACEHOLDER_SIDE } from "../tokens/media";
import { webElement } from "../web";
import { PillButton } from "./PillButton";
import { Text } from "./Text";

export type PhotoProps = {
  /**
   * The frame's width divided by its height. The frame keeps it exactly,
   * before and after the image arrives, so nothing around it moves.
   */
  ratio: number;
  /**
   * The tallest the frame may be. A taller frame gets narrower, keeps its
   * ratio and centres, so a portrait photo fits the screen whole.
   */
  maxHeight?: number;
  /** The photo's name for screen readers, already translated. */
  label: string;
  /** The image to show, ready to draw. Without it the frame shows its placeholder. */
  uri?: string;
  /**
   * What fills the frame until the image is there, and behind it: a blur of
   * the photo and its main colour. Leave it out when nobody vouches for it;
   * the frame then takes a calm tone of its surface.
   */
  placeholder?: { readonly blurhash?: string; readonly color?: string };
  /**
   * How an image whose ratio differs from the frame's fills it: `cover`
   * crops the edge, `contain` shows all of it on the placeholder.
   */
  fit?: "cover" | "contain";
  /**
   * Words in place of the image, such as why it is not there, with an
   * optional way on. They are not announced when they appear: a list that
   * scrolls past many would read each one out. A press of the way on moves
   * focus to the frame, so focus stays on the photo when the words go.
   */
  message?: {
    readonly text: string;
    readonly action?: { readonly label: string; readonly onPress: () => void };
  };
  testID?: string;
};

const HEX = /^#[0-9A-Fa-f]{6}$/;

/**
 * A photo in a frame of a fixed ratio with rounded corners, for the inset
 * of a panel. The frame has its final size from the first render: a
 * placeholder fills it until the image is there, and the image replaces it
 * at once, without a fade.
 */
export function Photo({
  ratio,
  maxHeight,
  label,
  uri,
  placeholder,
  fit = "cover",
  message,
  testID,
}: PhotoProps) {
  const theme = useTheme();
  const surface = useSurface();
  const safeRatio = Number.isFinite(ratio) && ratio > 0 ? ratio : 1;
  const blurhash = placeholder?.blurhash;
  const blur = useMemo(() => {
    if (blurhash === undefined) return null;
    const long = PHOTO_PLACEHOLDER_SIDE;
    const decoded =
      safeRatio >= 1
        ? decodeBlurhash(blurhash, long, long / safeRatio)
        : decodeBlurhash(blurhash, long * safeRatio, long);
    return decoded === null ? null : bmpDataUri(decoded);
  }, [blurhash, safeRatio]);
  const color = placeholder?.color;
  const fill = color !== undefined && HEX.test(color) ? color : surface.hairline;
  const showMessage = message !== undefined;
  const frame = useRef<ComponentRef<typeof View>>(null);
  const action = message?.action;
  const onAction =
    action === undefined
      ? undefined
      : () => {
          const view = frame.current;
          if (view !== null) {
            if (Platform.OS === "web") webElement(view)?.focus();
            else AccessibilityInfo.sendAccessibilityEvent(view, "focus");
          }
          action.onPress();
        };
  return (
    <View
      {...(testID !== undefined && { testID })}
      style={{
        width: "100%",
        aspectRatio: safeRatio,
        alignSelf: "center",
        ...(maxHeight !== undefined && { maxWidth: maxHeight * safeRatio }),
      }}
    >
      <View
        {...partID(testID, "image")}
        ref={frame}
        // Out of the Tab order; focus comes here from the message's button.
        tabIndex={-1}
        accessible
        role="img"
        aria-label={label}
        style={[
          StyleSheet.absoluteFill,
          {
            borderRadius: theme.radius.card,
            overflow: "hidden",
            backgroundColor: showMessage ? surface.hairline : fill,
          },
        ]}
      >
        {!showMessage && blur !== null && (
          <Image
            {...partID(testID, "placeholder")}
            source={{ uri: blur }}
            accessible={false}
            // The frame carries the name; on the web the drawn pictures
            // inside it are decoration, with an empty alt.
            accessibilityLabel=""
            contentFit="fill"
            transition={null}
            style={StyleSheet.absoluteFill}
          />
        )}
        {!showMessage && uri !== undefined && (
          <Image
            {...partID(testID, "bytes")}
            source={{ uri }}
            accessible={false}
            accessibilityLabel=""
            contentFit={fit}
            transition={null}
            style={StyleSheet.absoluteFill}
          />
        )}
      </View>
      {message !== undefined && (
        <View
          {...partID(testID, "message")}
          style={[
            StyleSheet.absoluteFill,
            {
              alignItems: "center",
              justifyContent: "center",
              gap: theme.space.md,
              padding: theme.space.lg,
            },
          ]}
        >
          <Text tone="muted" align="center">
            {message.text}
          </Text>
          {action !== undefined && onAction !== undefined && (
            <PillButton label={action.label} onPress={onAction} />
          )}
        </View>
      )}
    </View>
  );
}
