// The images of a post, each fetched through the one image store while it
// is on screen or near it, drawn in the frame its creator signed, and named
// by its alt text. Several images in a row are one set that shows one image
// at a time.

import type { MessageId } from "@whitespace/i18n";
import {
  IconButton,
  PHOTO_MAX_HEIGHT,
  PHOTO_MAX_SCREEN_SHARE,
  Photo,
  Text,
  useTheme,
} from "@whitespace/ui";
import { type ReactNode, useEffect, useMemo, useRef, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { Dimensions, I18nManager, PanResponder, View } from "react-native";
import type { ImageFailure, PostImage } from "../images/read";
import type { ImageState, ImageStore } from "../state/images";

const FAILURES: Record<ImageFailure, MessageId> = {
  unreachable: "image.failed.unreachable",
  altered: "image.failed.altered",
  unlisted: "image.failed.unlisted",
  format: "image.failed.format",
  undecodable: "image.failed.undecodable",
  too_large: "image.failed.tooLarge",
  platform: "image.failed.platform",
};

/**
 * How far a finger moves sideways before a set turns to the next image:
 * far enough that a scroll of the list that drifts sideways does not.
 */
const SWIPE_DISTANCE = 40;

/**
 * Where a set turns when a finger lifts after moving `dx` sideways: 1 to
 * the next image, -1 to the previous one, 0 for a move shorter than
 * `SWIPE_DISTANCE`. A swipe towards the start of the line shows the next
 * image, so in a layout from right to left it goes the other way.
 */
export function swipeStep(dx: number, rightToLeft: boolean): -1 | 0 | 1 {
  if (Math.abs(dx) < SWIPE_DISTANCE) return 0;
  return (rightToLeft ? dx > 0 : dx < 0) ? 1 : -1;
}

function useImageState(store: ImageStore, image: PostImage): ImageState {
  const get = () => store.stateOf(image);
  return useSyncExternalStore(store.subscribe, get, get);
}

/** Keeps `image` wanted from the store while `wanted` holds. */
export function useWanted(store: ImageStore, image: PostImage, wanted: boolean): void {
  useEffect(() => (wanted ? store.want(image) : undefined), [store, image, wanted]);
}

/** The name of an image for screen readers: its alt text, or a sentence that it has none. */
function useLabel(image: PostImage): string {
  const intl = useIntl();
  return image.altText === ""
    ? intl.formatMessage({ id: "timeline.imageWithoutAlt" })
    : image.altText;
}

type PhotoProps = {
  store: ImageStore;
  image: PostImage;
  /** The tallest the frame may be, where the place it stands in does not say. */
  maxHeight?: number;
  testID?: string;
};

/**
 * One image in its signed frame. The hub's hints fill it until the bytes
 * arrive and stay behind them only while they agree with the decoded size;
 * a failure drops them and says what happened, with "Try again" where
 * another try can help.
 */
export function PostPhoto({ store, image, maxHeight, testID }: PhotoProps) {
  const intl = useIntl();
  const state = useImageState(store, image);
  const label = useLabel(image);
  const hints = image.hints;
  const placeholder =
    hints === null || (state.kind === "shown" && !state.hintsFit)
      ? undefined
      : { blurhash: hints.blurhash, color: hints.dominantColour };
  return (
    <Photo
      ratio={image.ratio}
      {...(maxHeight !== undefined && { maxHeight })}
      label={label}
      fit="cover"
      {...(placeholder !== undefined && { placeholder })}
      {...(state.kind === "shown" && {
        uri: state.uri,
        size: { width: state.width, height: state.height },
      })}
      {...(state.kind === "failed" && {
        message: {
          text: intl.formatMessage({ id: FAILURES[state.failure] }),
          ...(state.retry && {
            action: {
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => store.retry(image),
            },
          }),
        },
      })}
      {...(testID !== undefined && { testID })}
    />
  );
}

const onScreenChange = (change: () => void) => {
  const subscription = Dimensions.addEventListener("change", change);
  return () => subscription.remove();
};
const screenHeight = () => Dimensions.get("screen").height;

/**
 * The tallest a photo of a post may be on this screen. It reads the
 * screen, which changes when the device turns, and not the window, which
 * a phone's browser resizes while the person scrolls.
 */
export function usePhotoMaxHeight(): number {
  const height = useSyncExternalStore(onScreenChange, screenHeight, screenHeight);
  return Math.round(Math.min(height * PHOTO_MAX_SCREEN_SHARE, PHOTO_MAX_HEIGHT));
}

export type PostImagesProps = {
  store: ImageStore;
  /** The consecutive images of a post, in its order. */
  images: readonly PostImage[];
  /** Whether the post is on screen or near it, on a screen that is open. */
  near: boolean;
  testID?: string;
};

/**
 * A run of a post's images: one alone, or a set of several that shows one
 * at a time. A set keeps the frame of its first image, which the creator
 * chose to lead with, and fits any other image whole inside it, so nothing
 * the creator framed is cut off and the post does not change height as
 * the person moves through it. The image shown and the one either side are
 * fetched while the post is near; the others wait until the person turns
 * to them. A finger swipes, and the buttons below move back and on for a
 * mouse and the keyboard, from the last image to the first and back.
 */
export function PostImages({ store, images, near, testID }: PostImagesProps) {
  const maxHeight = usePhotoMaxHeight();
  const first = images[0];
  if (first === undefined) return null;
  if (images.length === 1) {
    return (
      <Wanted store={store} image={first} wanted={near}>
        <PostPhoto
          store={store}
          image={first}
          maxHeight={maxHeight}
          {...(testID !== undefined && { testID })}
        />
      </Wanted>
    );
  }
  return (
    <PhotoSet
      store={store}
      images={images}
      near={near}
      maxHeight={maxHeight}
      {...(testID !== undefined && { testID })}
    />
  );
}

function Wanted({
  store,
  image,
  wanted,
  children,
}: {
  store: ImageStore;
  image: PostImage;
  wanted: boolean;
  children?: ReactNode;
}) {
  useWanted(store, image, wanted);
  return children ?? null;
}

function PhotoSet({
  store,
  images,
  near,
  maxHeight,
  testID,
}: Required<Pick<PostImagesProps, "store" | "images" | "near">> & {
  maxHeight: number;
  testID?: string;
}) {
  const theme = useTheme();
  const intl = useIntl();
  const [index, setIndex] = useState(0);
  const length = images.length;
  const at = Math.min(index, length - 1);
  const turn = (step: number) => setIndex((current) => (current + step + length) % length);
  const turnRef = useRef(turn);
  turnRef.current = turn;
  // The frame of the first image holds every image of the set. Its height
  // is known from its ratio and the window, so the set never jumps.
  const frame = images[0];
  const swipe = useMemo(
    () =>
      PanResponder.create({
        onMoveShouldSetPanResponder: (_, { dx, dy }) =>
          Math.abs(dx) > 10 && Math.abs(dx) > 2 * Math.abs(dy),
        onPanResponderRelease: (_, { dx }) => {
          const step = swipeStep(dx, I18nManager.isRTL);
          if (step !== 0) turnRef.current(step);
        },
      }),
    [],
  );
  if (frame === undefined) return null;
  const shown = images[at] ?? frame;
  return (
    <View style={{ gap: theme.space.xs }} {...(testID !== undefined && { testID })}>
      {images.map((image, i) => {
        // The image shown and its neighbours, the first and the last next
        // to each other, as the buttons go round.
        const distance = Math.min(Math.abs(i - at), length - Math.abs(i - at));
        return (
          // biome-ignore lint/suspicious/noArrayIndexKey: a set's images are signed in a fixed order, and one image may stand in it twice.
          <Wanted key={i} store={store} image={image} wanted={near && distance <= 1} />
        );
      })}
      <View
        {...swipe.panHandlers}
        {...(testID !== undefined && { testID: `${testID}-swipe` })}
        style={{
          width: "100%",
          aspectRatio: frame.ratio,
          maxWidth: maxHeight * frame.ratio,
          alignSelf: "center",
          alignItems: "center",
          justifyContent: "center",
        }}
      >
        <SetPage
          store={store}
          image={shown}
          frameRatio={frame.ratio}
          maxHeight={maxHeight}
          {...(testID !== undefined && { testID: `${testID}-photo` })}
        />
      </View>
      <View
        style={{
          flexDirection: "row",
          alignItems: "center",
          justifyContent: "center",
          gap: theme.space.sm,
        }}
      >
        <IconButton
          icon="back"
          label={intl.formatMessage({ id: "image.previous" })}
          onPress={() => turn(-1)}
          {...(testID !== undefined && { testID: `${testID}-previous` })}
        />
        <Text variant="caption" tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "image.position" }, { position: at + 1, last: length })}
        </Text>
        <IconButton
          icon="forward"
          label={intl.formatMessage({ id: "image.next" })}
          onPress={() => turn(1)}
          {...(testID !== undefined && { testID: `${testID}-next` })}
        />
      </View>
    </View>
  );
}

/**
 * One image of a set inside the set's frame: as wide as the frame when it
 * is as wide or wider for its height, else as tall, centred both ways.
 */
function SetPage({
  store,
  image,
  frameRatio,
  maxHeight,
  testID,
}: {
  store: ImageStore;
  image: PostImage;
  frameRatio: number;
  maxHeight: number;
  testID?: string;
}) {
  const wider = image.ratio >= frameRatio;
  return (
    <View
      style={wider ? { width: "100%" } : { height: "100%", aspectRatio: image.ratio, maxHeight }}
    >
      <PostPhoto
        store={store}
        image={image}
        maxHeight={maxHeight}
        {...(testID !== undefined && { testID })}
      />
    </View>
  );
}
