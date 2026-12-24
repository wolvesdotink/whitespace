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
  type PhotoProps as PhotoFrameProps,
  SurfaceProvider,
  Text,
  useTheme,
} from "@whitespace/ui";
import {
  type ReactNode,
  type RefObject,
  useEffect,
  useEffectEvent,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import { useIntl } from "react-intl";
import {
  Dimensions,
  I18nManager,
  Modal,
  PanResponder,
  PixelRatio,
  Platform,
  ScrollView,
  useWindowDimensions,
  View,
} from "react-native";
import { initialWindowMetrics, useSafeAreaInsets } from "react-native-safe-area-context";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus, refocus } from "../components/focus";
import type { ImageFailure, PostImage } from "../images/read";
import { filesFor } from "../images/versions";
import type { ImageState, ImageStore } from "../state/images";
import { useNodeQuestion } from "./NodeQuestion";

const FAILURES: Record<ImageFailure, MessageId> = {
  unreachable: "image.failed.unreachable",
  away: "image.failed.away",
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

/**
 * The file of `image` to load for a frame at most `maxHeight` tall: the
 * smallest that fills it on this screen, or a larger one that is there already.
 */
export function useFile(store: ImageStore, image: PostImage, maxHeight: number): PostImage {
  const window = useWindowDimensions();
  const { layout } = useTheme();
  const frame = Math.min(window.width, layout.maxContentWidth, maxHeight * image.ratio);
  const width = frame * PixelRatio.get();
  const files = useMemo(() => filesFor(image, width), [image, width]);
  const place = () => files.findIndex((file) => store.stateOf(file).kind === "shown");
  return files[useSyncExternalStore(store.subscribe, place, place)] ?? files[0] ?? image;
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
  /** Another file of the image, drawn until this one is there, or if it cannot be had. */
  meanwhile?: PostImage;
  /** Its name for screen readers, where its alt text alone does not say it. */
  label?: string;
  /** The tallest the frame may be, where the place it stands in does not say. */
  maxHeight?: number;
  /** What a tap on the image does. */
  press?: PhotoFrameProps["press"];
  /**
   * Opens the question about somebody's own computer (`useNodeQuestion`), or
   * `null` while it is open, and for the picture of a player, whose play
   * button asks.
   */
  onAsk: (() => void) | null;
  frameRef: RefObject<FocusTarget | null>;
  testID?: string;
};

/**
 * One image in its signed frame. The hub's hints fill it until the bytes
 * arrive and stay behind them only while they agree with the decoded size;
 * a failure drops them and says what happened, with "Try again" where
 * another try can help. For a photo on somebody's own computer that may
 * not be asked, or does not answer now, they stay under the words.
 */
export function PostPhoto({
  store,
  image,
  meanwhile = image,
  label,
  maxHeight,
  press,
  onAsk,
  frameRef,
  testID,
}: PhotoProps) {
  const intl = useIntl();
  const own = useImageState(store, image);
  const other = useImageState(store, meanwhile);
  const state = own.kind !== "shown" && other.kind === "shown" ? other : own;
  const name = useLabel(image);
  const hints = image.hints;
  const placeholder =
    hints === null || (state.kind === "shown" && !state.hintsFit)
      ? undefined
      : { blurhash: hints.blurhash, color: hints.dominantColour };
  return (
    <Photo
      ratio={image.ratio}
      {...(maxHeight !== undefined && { maxHeight })}
      {...(press !== undefined && (state.kind !== "asks" || press.icon !== undefined) && { press })}
      label={label ?? name}
      frameRef={frameRef}
      fit="cover"
      {...(placeholder !== undefined && { placeholder })}
      {...(state.kind === "shown" && {
        uri: state.uri,
        size: { width: state.width, height: state.height },
      })}
      {...(state.kind === "asks" &&
        onAsk !== null && {
          message: {
            text: intl.formatMessage({ id: "node.kept" }),
            overPlaceholder: true,
            action: { label: intl.formatMessage({ id: "node.show" }), onPress: onAsk },
          },
        })}
      {...(state.kind === "failed" && {
        message: {
          text: intl.formatMessage({ id: FAILURES[state.failure] }),
          overPlaceholder: state.failure === "away",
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
 * mouse and the keyboard, from the last image to the first and back. A tap
 * opens the image alone, and the set stays at the one last shown there.
 */
export function PostImages({ store, images, near, testID }: PostImagesProps) {
  const maxHeight = usePhotoMaxHeight();
  const first = images[0];
  if (first === undefined) return null;
  if (images.length === 1) {
    return (
      <SinglePhoto
        store={store}
        image={first}
        near={near}
        maxHeight={maxHeight}
        {...(testID !== undefined && { testID })}
      />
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

function SinglePhoto({
  near,
  ...photo
}: Pick<PhotoProps, "store" | "image" | "testID"> & { near: boolean; maxHeight: number }) {
  const { store, maxHeight } = photo;
  const image = useFile(store, photo.image, maxHeight);
  useWanted(store, image, near);
  const { question, ...asking } = useNodeQuestion(store, image);
  return (
    <>
      <OpeningPhoto {...photo} image={image} {...asking} />
      <UnderPhoto>{question}</UnderPhoto>
    </>
  );
}

/** Lines the question up with the text of the post (`PostCard` in `Timeline.tsx`). */
function UnderPhoto({ children }: { children: ReactNode }) {
  const { space } = useTheme();
  if (children === null) return null;
  return <View style={{ paddingHorizontal: space.xl - space.sm }}>{children}</View>;
}

/**
 * Fetches `image` for a frame at most `maxHeight` tall while it is `wanted`.
 * `children` draws the file it chose.
 */
export function Wanted({
  store,
  image,
  maxHeight,
  wanted,
  children,
}: {
  store: ImageStore;
  image: PostImage;
  maxHeight: number;
  wanted: boolean;
  children?: (file: PostImage) => ReactNode;
}) {
  const file = useFile(store, image, maxHeight);
  useWanted(store, file, wanted);
  return children?.(file) ?? null;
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
  const [open, setOpen] = useState(false);
  const length = images.length;
  const at = Math.min(index, length - 1);
  const turn = (step: number) => setIndex((current) => (current + step + length) % length);
  const turnRef = useRef(turn);
  turnRef.current = turn;
  const swiped = useRef(false);
  const place = useRef<FocusTarget>(null);
  const wasOpen = useRef(false);
  // The viewer gives focus back to the photo it opened from. If it closes at
  // one that failed to load, no such button is left, and this takes it.
  useEffect(() => {
    if (wasOpen.current && !open) refocus(place.current);
    wasOpen.current = open;
  }, [open]);
  // The frame of the first image holds every image of the set. Its height
  // is known from its ratio and the window, so the set never jumps.
  const frame = images[0];
  const shown = images[at] ?? null;
  const { question, ...asking } = useNodeQuestion(store, shown);
  const swipe = useMemo(
    () =>
      PanResponder.create({
        onMoveShouldSetPanResponder: (_, { dx, dy }) =>
          Math.abs(dx) > 10 && Math.abs(dx) > 2 * Math.abs(dy),
        onPanResponderGrant: () => {
          swiped.current = true;
        },
        onPanResponderRelease: (_, { dx }) => {
          const step = swipeStep(dx, I18nManager.isRTL);
          if (step !== 0) turnRef.current(step);
        },
      }),
    [],
  );
  if (frame === undefined || shown === null) return null;
  // They stand here and in the viewer, and one of the two says the place.
  const turns = (live: "polite" | "off") => (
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
      <Text variant="caption" tone="muted" aria-live={live}>
        {intl.formatMessage({ id: "image.position" }, { position: at + 1, last: length })}
      </Text>
      <IconButton
        icon="forward"
        label={intl.formatMessage({ id: "image.next" })}
        onPress={() => turn(1)}
        {...(testID !== undefined && { testID: `${testID}-next` })}
      />
    </View>
  );
  return (
    <View style={{ gap: theme.space.xs }} {...(testID !== undefined && { testID })}>
      {images.map((image, i) => {
        // The image shown and its neighbours, the first and the last next
        // to each other, as the buttons go round.
        const distance = Math.min(Math.abs(i - at), length - Math.abs(i - at));
        return (
          <Wanted
            // biome-ignore lint/suspicious/noArrayIndexKey: a set's images are signed in a fixed order, and one image may stand in it twice.
            key={i}
            store={store}
            image={image}
            maxHeight={maxHeight}
            wanted={near && distance <= 1}
          />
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
          turns={turns("polite")}
          swiped={swiped}
          onOpen={setOpen}
          {...asking}
          {...(testID !== undefined && { testID: `${testID}-photo` })}
        />
      </View>
      <View ref={place} tabIndex={-1}>
        {turns(open ? "off" : "polite")}
      </View>
      <UnderPhoto>{question}</UnderPhoto>
    </View>
  );
}

/**
 * One image of a set inside the set's frame: as wide as the frame when it
 * is as wide or wider for its height, else as tall, centred both ways.
 */
function SetPage({
  frameRatio,
  ...photo
}: OpeningPhotoProps & {
  frameRatio: number;
}) {
  const { store, maxHeight } = photo;
  const image = useFile(store, photo.image, maxHeight);
  const wider = image.ratio >= frameRatio;
  return (
    <View
      style={wider ? { width: "100%" } : { height: "100%", aspectRatio: image.ratio, maxHeight }}
    >
      <OpeningPhoto {...photo} image={image} />
    </View>
  );
}

type OpeningPhotoProps = Omit<PhotoProps, "maxHeight" | "press"> & {
  maxHeight: number;
  /** The way to the other images of a set. */
  turns?: ReactNode;
  onOpen?: (open: boolean) => void;
  /**
   * Whether the last press became a swipe: a browser clicks where the mouse
   * lets go, and that click opens nothing.
   */
  swiped?: RefObject<boolean>;
};

/** An image of a post, which opens alone on a tap. */
function OpeningPhoto({ turns, onOpen, swiped, ...photo }: OpeningPhotoProps) {
  const intl = useIntl();
  const [open, setOpen] = useState(false);
  const button = useRef<FocusTarget>(null);
  const show = (next: boolean) => {
    setOpen(next);
    onOpen?.(next);
  };
  return (
    <>
      <PostPhoto
        {...photo}
        press={{
          label: intl.formatMessage({ id: "image.enlarge" }),
          ref: button,
          onPressIn: () => {
            if (swiped !== undefined) swiped.current = false;
          },
          onPress: () => {
            if (swiped?.current === true) {
              // A screen reader's click comes without a press before it.
              swiped.current = false;
              return;
            }
            // Safari focuses no button on a click, and closing the viewer
            // gives focus back to what held it.
            focus(button.current);
            show(true);
          },
        }}
      />
      {open && (
        <PhotoViewer
          store={photo.store}
          image={photo.image.whole ?? photo.image}
          meanwhile={photo.image}
          turns={turns}
          onClose={() => show(false)}
        />
      )}
    </>
  );
}

/**
 * One image alone, the original, as large as the screen allows, with its description
 * below and, in a set, the way to the others. The button, Escape and Back
 * close it, and the page behind stays where it was.
 */
function PhotoViewer({
  store,
  image,
  meanwhile,
  turns,
  onClose,
}: Required<Pick<PhotoProps, "store" | "image" | "meanwhile">> & {
  turns: ReactNode;
  onClose: () => void;
}) {
  const theme = useTheme();
  const intl = useIntl();
  const insets = useSafeAreaInsets();
  // The viewer covers the whole screen, also where a notice above the
  // screens has taken the top inset from them.
  const top = Math.max(insets.top, initialWindowMetrics?.insets.top ?? 0);
  const label = useLabel(image);
  useWanted(store, image, true);
  const { question, ...asking } = useNodeQuestion(store, image);
  const [height, setHeight] = useState(0);
  const closing = useRef(false);
  const back = useEffectEvent(onClose);
  // An entry in the browser's history with the page's own state: Back
  // closes the viewer, and the router stays on the page.
  useEffect(() => {
    if (Platform.OS !== "web") return;
    const popped = () => back();
    window.history.pushState(window.history.state, "");
    window.addEventListener("popstate", popped);
    return () => window.removeEventListener("popstate", popped);
  }, []);
  const close = () => {
    if (Platform.OS !== "web") onClose();
    // Once: a second step back before the first arrives would leave the page.
    else if (!closing.current) window.history.back();
    closing.current = true;
  };
  const below = {
    width: "100%",
    maxWidth: theme.layout.maxContentWidth,
    alignSelf: "center",
    padding: theme.layout.gutter,
  } as const;
  return (
    <Modal aria-label={label} onRequestClose={close} statusBarTranslucent navigationBarTranslucent>
      <SurfaceProvider surface="frame">
        <View
          testID="photo-viewer"
          style={{
            flex: 1,
            backgroundColor: theme.colors.frame,
            paddingTop: top + theme.layout.gutter,
          }}
        >
          <View
            onLayout={({ nativeEvent }) => setHeight(nativeEvent.layout.height)}
            style={{ flex: 1, justifyContent: "center", marginHorizontal: theme.layout.gutter }}
          >
            <PostPhoto
              store={store}
              image={image}
              meanwhile={meanwhile}
              maxHeight={height}
              {...asking}
              testID="photo-viewer-photo"
            />
          </View>
          {question !== null && (
            <ScrollView style={{ flexGrow: 0 }} contentContainerStyle={below}>
              {question}
            </ScrollView>
          )}
          {image.altText !== "" && (
            // A long description scrolls, also by keyboard.
            <ScrollView
              tabIndex={0}
              style={{ flexGrow: 0, maxHeight: "30%" }}
              contentContainerStyle={below}
            >
              <Text>{image.altText}</Text>
            </ScrollView>
          )}
          <BottomBar>
            <IconButton
              icon="close"
              label={intl.formatMessage({ id: "image.close" })}
              onPress={close}
            />
            <View style={{ marginStart: "auto" }}>{turns}</View>
          </BottomBar>
        </View>
      </SurfaceProvider>
    </Modal>
  );
}
