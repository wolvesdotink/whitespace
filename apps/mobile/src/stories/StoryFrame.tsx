import { SurfaceProvider, Text, textPostLayout, useTheme } from "@whitespace/ui";
import { type ComponentProps, useRef } from "react";
import { useIntl } from "react-intl";
import { type GestureResponderEvent, Pressable, ScrollView, View } from "react-native";
import { useNodeQuestion } from "../page/NodeQuestion";
import { PostPhoto, useWanted } from "../page/PostImages";
import type { StoryContent } from "../session/controller";
import type { ImageStore } from "../state/images";

/**
 * One story in the 9:16 frame. A text story shows its caption and its
 * text in the layout a text post of its length gets. An image story shows
 * its picture filling the frame, drawn as a post's picture is, with the
 * caption above the frame. What marks a story as advertising stands above
 * the frame of either, so no picture lies behind it and no long text scrolls
 * it away, and begins the frame's name. With `onStep`, a tap on the end half goes on,
 * on the start half back; the viewer's buttons do the same for a keyboard
 * and a screen reader, so the frame is no control of its own. The picture
 * is fetched only while `wanted` holds. The question about somebody's own
 * computer stands below the frame, where a tap does not turn the story.
 */
export function StoryFrame({
  content,
  caption,
  label,
  paidPartnership,
  onStep,
  store,
  testID = "story",
  wanted = true,
}: {
  content: StoryContent;
  caption: string;
  label: string;
  paidPartnership: boolean;
  onStep?: (step: 1 | -1) => void;
  store: ImageStore;
  testID?: string;
  wanted?: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const advertising = paidPartnership ? intl.formatMessage({ id: "advertising.label" }) : null;
  const width = useRef(0);
  const step = (event: GestureResponderEvent) => {
    const start = event.nativeEvent.locationX < width.current / 2;
    onStep?.(start === (theme.direction === "rtl") ? 1 : -1);
  };
  const { question, ...asking } = useNodeQuestion(
    store,
    content.kind === "image" ? content.image : null,
  );
  const captionText = (
    <Text variant="caption" tone="muted">
      {caption}
    </Text>
  );

  let inside: React.ReactElement;
  if (content.kind === "image") {
    inside = (
      <Pressable
        accessible={false}
        focusable={false}
        tabIndex={-1}
        onPress={step}
        style={{ flex: 1 }}
      >
        <StoryPhoto
          image={content.image}
          store={store}
          testID={`${testID}-image`}
          wanted={wanted}
          {...asking}
        />
      </Pressable>
    );
  } else {
    inside = (
      <ScrollView contentContainerStyle={{ flexGrow: 1 }}>
        <Pressable
          accessible={false}
          focusable={false}
          tabIndex={-1}
          onPress={step}
          style={{
            flexGrow: 1,
            justifyContent: "center",
            gap: theme.space.md,
            padding: theme.space.xl,
          }}
        >
          {captionText}
          <Text variant={textPostLayout(content.text) === "display" ? "display" : "body"}>
            {content.text}
          </Text>
        </Pressable>
      </ScrollView>
    );
  }
  return (
    <>
      {advertising !== null && (
        <Text variant="label" testID={`${testID}-advertising`}>
          {advertising}
        </Text>
      )}
      {content.kind === "image" && captionText}
      <View style={{ flex: 1, alignItems: "center", paddingBottom: theme.space.sm }}>
        <View
          role="region"
          aria-label={advertising === null ? label : `${advertising}, ${label}`}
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
          <SurfaceProvider surface="panel">{inside}</SurfaceProvider>
        </View>
      </View>
      {question !== null && <ScrollView style={{ flexGrow: 0 }}>{question}</ScrollView>}
    </>
  );
}

/** A story's picture, wanted from the store while `wanted` holds. */
function StoryPhoto({ wanted, ...props }: ComponentProps<typeof PostPhoto> & { wanted: boolean }) {
  useWanted(props.store, props.image, wanted);
  return <PostPhoto {...props} />;
}
