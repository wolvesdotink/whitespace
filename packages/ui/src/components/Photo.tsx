import { Image } from "expo-image";
import { type ComponentRef, type Ref, type RefObject, useMemo, useRef, useState } from "react";
import { AccessibilityInfo, Platform, Pressable, StyleSheet, View } from "react-native";
import { bmpDataUri, decodeBlurhash } from "../blurhash";
import { Icon } from "../icons/Icon";
import type { IconName } from "../icons/icon-list";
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
   * before and after the image arrives, so nothing around it moves. Only a
   * `message` that needs more room makes it taller.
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
   * The size of the image `uri` draws, in its own pixels, once it is known.
   * An image smaller than the frame is then drawn at that size, one pixel
   * to a layout point, centred on the placeholder's colour, rather than
   * scaled up until its pixels show; the blur goes, since it stands for an
   * image still on its way. The frame keeps its size either way. Without
   * it, or for an image as large as the frame, the image fills the frame.
   */
  size?: { readonly width: number; readonly height: number };
  /**
   * What fills the frame until the image is there, and behind it: a blur of
   * the photo and its main colour, or in place of the blur `preview`, the
   * address of a small copy, ready to draw. Leave it out when nobody vouches
   * for it; the frame then takes a calm tone of its surface.
   */
  placeholder?: {
    readonly blurhash?: string;
    readonly color?: string;
    readonly preview?: string;
  };
  /**
   * How an image whose ratio differs from the frame's fills it: `cover`
   * crops the edge, `contain` shows all of it on the placeholder.
   */
  fit?: "cover" | "contain";
  /**
   * Words in place of the image, such as why it is not there, with an
   * optional way on. They are not announced when they appear: a list that
   * scrolls past many would read each one out. A press of the way on moves
   * focus to the frame, so focus stays on the photo when the words go. With
   * `overPlaceholder` the placeholder stays, and the words stand on a plate
   * over it: for an image that may still come.
   */
  message?: {
    readonly text: string;
    readonly overPlaceholder?: boolean;
    readonly action?: { readonly label: string; readonly onPress: () => void };
  };
  /**
   * What a tap anywhere on the photo does, as a button of its own over the
   * frame, so the photo keeps its role and name. Not while a message shows.
   */
  press?: {
    readonly label: string;
    readonly onPress: () => void;
    readonly onPressIn?: () => void;
    readonly ref?: Ref<ComponentRef<typeof Pressable>>;
    /**
     * Drawn in the middle of the photo, or `null` where it would lie under
     * something else. The press then repeats a button that
     * stands beside the photo, so it is for the finger and the mouse only:
     * screen readers and the Tab key pass over it.
     */
    readonly icon?: IconName | null;
  };
  /** The frame, for a caller that gives focus back to the photo. */
  frameRef?: RefObject<ComponentRef<typeof View> | null>;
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
  size,
  placeholder,
  fit = "cover",
  message,
  press,
  frameRef,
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
  const stand = placeholder?.preview ?? blur;
  const color = placeholder?.color;
  const fill = color !== undefined && HEX.test(color) ? color : surface.hairline;
  const showMessage = message !== undefined;
  const plate = message?.overPlaceholder === true;
  const showPlaceholder = !showMessage || plate;
  const known =
    uri !== undefined &&
    size !== undefined &&
    Number.isFinite(size.width) &&
    Number.isFinite(size.height) &&
    size.width > 0 &&
    size.height > 0
      ? size
      : undefined;
  // Never larger than the frame: the frame's own size caps each side.
  const drawn =
    known === undefined
      ? StyleSheet.absoluteFill
      : { width: known.width, height: known.height, maxWidth: "100%", maxHeight: "100%" };
  const [box, setBox] = useState<{ width: number; height: number } | null>(null);
  const smaller =
    known !== undefined && box !== null && (known.width < box.width || known.height < box.height);
  const ownFrame = useRef<ComponentRef<typeof View>>(null);
  const frame = frameRef ?? ownFrame;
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
        // A phone takes the height from the full width, before `maxWidth` narrows it.
        ...(showMessage ? { flexDirection: "row" } : { aspectRatio: safeRatio, maxHeight }),
        alignSelf: "center",
        ...(maxHeight !== undefined && { maxWidth: maxHeight * safeRatio }),
      }}
    >
      {showMessage && (
        // Beside the words and under them, so the frame is as tall as the taller of the two.
        <View style={{ width: "100%", aspectRatio: safeRatio, marginEnd: "-100%" }} />
      )}
      <View
        {...partID(testID, "image")}
        ref={frame}
        // Out of the Tab order; focus comes here from the message's button.
        tabIndex={-1}
        accessible
        role="img"
        aria-label={label}
        onLayout={({ nativeEvent: { layout } }) =>
          setBox((now) =>
            now?.width === layout.width && now.height === layout.height
              ? now
              : { width: layout.width, height: layout.height },
          )
        }
        style={[
          StyleSheet.absoluteFill,
          {
            borderRadius: theme.radius.card,
            overflow: "hidden",
            alignItems: "center",
            justifyContent: "center",
            // Muted words read on the fill of a control, and not everywhere on a hairline.
            backgroundColor: showPlaceholder
              ? fill
              : showMessage
                ? surface.control
                : surface.hairline,
          },
        ]}
      >
        {showPlaceholder && stand !== null && !smaller && (
          <Image
            {...partID(testID, "placeholder")}
            source={{ uri: stand }}
            cachePolicy="memory"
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
            // The caller owns the bytes and frees them; a phone would keep
            // a copy of its own on the disk.
            cachePolicy="memory"
            // iOS would decode a stranger's picture in full, up to 256 MB,
            // before it scales it to the frame. No other platform reads this.
            enforceEarlyResizing
            accessible={false}
            accessibilityLabel=""
            contentFit={fit}
            transition={null}
            style={drawn}
          />
        )}
      </View>
      {press !== undefined && !showMessage && (
        <Pressable
          {...partID(testID, "press")}
          {...(press.ref !== undefined && { ref: press.ref })}
          role="button"
          aria-label={press.label}
          onPress={press.onPress}
          {...(press.onPressIn !== undefined && { onPressIn: press.onPressIn })}
          {...(press.icon !== undefined && {
            accessible: false,
            "aria-hidden": true,
            focusable: false,
            tabIndex: -1,
          })}
          style={[
            StyleSheet.absoluteFill,
            { borderRadius: theme.radius.card, alignItems: "center", justifyContent: "center" },
          ]}
        >
          {press.icon != null && (
            <View
              style={{
                padding: theme.space.lg,
                borderRadius: theme.radius.pill,
                backgroundColor: theme.colors.ink,
              }}
            >
              <Icon name={press.icon} active color="onInk" decorative />
            </View>
          )}
        </Pressable>
      )}
      {message !== undefined && (
        <View
          {...partID(testID, "message")}
          style={{
            width: "100%",
            alignItems: "center",
            justifyContent: "center",
            padding: theme.space.lg,
          }}
        >
          <View
            style={{
              alignItems: "center",
              gap: theme.space.md,
              ...(plate && {
                padding: theme.space.md,
                borderRadius: theme.radius.thumbnail,
                backgroundColor: surface.background,
              }),
            }}
          >
            <Text tone="muted" align="center">
              {message.text}
            </Text>
            {action !== undefined && onAction !== undefined && (
              <PillButton label={action.label} onPress={onAction} />
            )}
          </View>
        </View>
      )}
    </View>
  );
}
