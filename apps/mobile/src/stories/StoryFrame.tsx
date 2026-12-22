import type { MessageId } from "@whitespace/i18n";
import { Photo, SurfaceProvider, Text, textPostLayout, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { Pressable, ScrollView, View } from "react-native";
import type { ImageFailure, PostImage } from "../images/read";
import type { StoryContent } from "../session/controller";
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
 * One story in the 9:16 frame. A text story shows its text in the layout
 * a text post of its length gets. An image story shows its picture
 * filling the frame, with the picture's description as its accessible
 * name. With `onStep`, a tap on the end half goes on, on the start half
 * back; the viewer's buttons do the same for a keyboard and a screen
 * reader, so the frame is no control of its own.
 */
export function StoryFrame({
  content,
  caption,
  label,
  onStep,
  store,
  onShowing,
  testID = "story",
}: {
  content: StoryContent;
  caption: string;
  label: string;
  onStep?: (step: 1 | -1) => void;
  store?: ImageStore;
  onShowing?: ((showing: boolean) => void) | undefined;
  testID?: string;
}) {
  const theme = useTheme();
  const width = useRef(0);

  if (content.kind === "image" && store !== undefined) {
    return (
      <View style={{ flex: 1, alignItems: "center", paddingBottom: theme.space.sm }}>
        <View
          role="region"
          aria-label={label}
          testID={testID}
          style={{
            height: "100%",
            maxWidth: "100%",
            aspectRatio: 9 / 16,
            borderRadius: theme.radius.panel,
            overflow: "hidden",
          }}
          onLayout={(event) => {
            width.current = event.nativeEvent.layout.width;
          }}
        >
          <Pressable
            accessible={false}
            focusable={false}
            onPress={(event) => {
              const start = event.nativeEvent.locationX < width.current / 2;
              onStep?.(start === (theme.direction === "rtl") ? 1 : -1);
            }}
            style={{ flex: 1 }}
          >
            <ImageStory
              image={content.image}
              store={store}
              {...(onShowing !== undefined && { onShowing })}
              testID={testID}
            />
          </Pressable>
        </View>
      </View>
    );
  }

  const text = content.kind === "text" ? content.text : "";
  const layout = textPostLayout(text);
  return (
    <View style={{ flex: 1, alignItems: "center", paddingBottom: theme.space.sm }}>
      <View
        role="region"
        aria-label={label}
        testID={testID}
        style={{
          height: "100%",
          maxWidth: "100%",
          aspectRatio: 9 / 16,
          backgroundColor: theme.colors.panel,
          borderRadius: theme.radius.panel,
          overflow: "hidden",
        }}
        onLayout={(event) => {
          width.current = event.nativeEvent.layout.width;
        }}
      >
        <SurfaceProvider surface="panel">
          <ScrollView contentContainerStyle={{ flexGrow: 1 }}>
            <Pressable
              accessible={false}
              focusable={false}
              onPress={(event) => {
                const start = event.nativeEvent.locationX < width.current / 2;
                onStep?.(start === (theme.direction === "rtl") ? 1 : -1);
              }}
              style={{
                flexGrow: 1,
                justifyContent: "center",
                gap: theme.space.md,
                padding: theme.space.xl,
              }}
            >
              <Text variant="caption" tone="muted">
                {caption}
              </Text>
              <Text variant={layout === "display" ? "display" : "body"}>{text}</Text>
            </Pressable>
          </ScrollView>
        </SurfaceProvider>
      </View>
    </View>
  );
}

function ImageStory({
  image,
  store,
  onShowing,
  testID,
}: {
  image: PostImage;
  store: ImageStore;
  onShowing?: ((showing: boolean) => void) | undefined;
  testID: string;
}) {
  const intl = useIntl();
  const get = () => store.stateOf(image);
  const state: ImageState = useSyncExternalStore(store.subscribe, get, get);
  useEffect(() => store.want(image), [store, image]);
  const showing = state.kind === "shown";
  const onShowingRef = useRef(onShowing);
  onShowingRef.current = onShowing;
  useEffect(() => {
    onShowingRef.current?.(showing);
  }, [showing]);

  const label = image.altText === ""
    ? intl.formatMessage({ id: "timeline.imageWithoutAlt" })
    : image.altText;

  const hints = image.hints;
  const placeholder =
    hints === null || (state.kind === "shown" && !state.hintsFit)
      ? undefined
      : { blurhash: hints.blurhash, color: hints.dominantColour };

  return (
    <Photo
      ratio={9 / 16}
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
      testID={`${testID}-image`}
    />
  );
}
