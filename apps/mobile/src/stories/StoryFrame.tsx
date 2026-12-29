import {
  type LinkTarget,
  PillButton,
  SurfaceProvider,
  Text,
  textPostLayout,
  useTheme,
} from "@whitespace/ui";
import { type ComponentProps, useRef, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { type GestureResponderEvent, Platform, Pressable, ScrollView, View } from "react-native";
import { useSwipe } from "../components/swipe";
import { AdvertisingLabel } from "../page/AdvertisingLabel";
import { type Advertised, advertisingOf } from "../page/advertising";
import { cameBackLine, marksOf, type Signed } from "../page/cameBack";
import { MarkLine } from "../page/MarkLine";
import { useNodeQuestion } from "../page/NodeQuestion";
import { PostPhoto, useWanted } from "../page/PostImages";
import { RecordingPlayer, type RecordingPlayerProps } from "../player/RecordingPlayer";
import type { StoryContent } from "../session/controller";
import type { ImageStore } from "../state/images";
import { PictureWords } from "./PictureWords";

const web = Platform.OS === "web";

/**
 * The height of the frame beside other content, as the writer's preview, and
 * the least it has in the viewer, where the screen scrolls before it gets lower. At 9:16 the frame is then 202 pt wide, narrower
 * than the column of a 360 pt screen, and a short text shows in display
 * type, as the screenshots of the browser suite show.
 */
export const PREVIEW_HEIGHT = 360;
/** The height of the frame of a video, which leaves its slider room between the other controls. */
export const VIDEO_HEIGHT = 560;

/**
 * One story in the 9:16 frame. A text story shows its caption and its
 * text in the layout a text post of its length gets. An image story shows
 * its picture filling the frame, drawn as a post's picture is, with the
 * caption above the frame. A video story shows its video that way, with the
 * controls below it, and `drive` says whether it plays. What marks a story as advertising, and its author as one with a new key, stands above
 * the frame of each, so no picture lies behind it and no long text scrolls
 * it away, and begins the frame's name. With `onStep`, a tap on the end half goes on,
 * on the start half back; the viewer's buttons do the same for a keyboard
 * and a screen reader, so the frame is no control of its own. A swipe to the
 * side does what the tap does, and one down calls `onClose`, except in a text
 * that scrolls and where the screen is `scrolled`: there it scrolls. The line and
 * the buttons above the picture then stand below it. Without `onStep` the frame takes no swipe.
 * The words of a story lie over its picture, unless the picture failed and its
 * sentence stands there. With `onStep`, buttons above the frame hide them and open
 * the ones that do not fit, which pauses the viewer.
 * The picture is fetched only while `wanted` holds. The question about somebody's own
 * computer stands below the frame, where a tap does not turn the story.
 */
export function StoryFrame({
  content,
  caption,
  label,
  marks,
  authorPage,
  onStep,
  onClose,
  scrolled = false,
  drive,
  store,
  testID = "story",
  wanted = true,
}: {
  content: StoryContent;
  caption: string;
  label: string;
  /** What its reader has to know of it. */
  marks: Advertised & Signed;
  /** Where the line of an author with a new key leads. */
  authorPage?: LinkTarget | undefined;
  onStep?: (step: 1 | -1) => void;
  onClose?: () => void;
  scrolled?: boolean;
  drive?: Omit<NonNullable<RecordingPlayerProps["drive"]>, "onTap">;
  store: ImageStore;
  testID?: string;
  wanted?: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const advertising = advertisingOf(marks, intl);
  const cameBack = cameBackLine(marks, intl);
  const said = marksOf(marks, intl);
  const width = useRef(0);
  // What the screen leaves for the frame.
  const [space, setSpace] = useState<{ width: number; height: number } | null>(null);
  // How tall the frame and the text in it are.
  const [room, setRoom] = useState(0);
  const [text, setText] = useState(0);
  const words = content.kind === "text" ? null : content.words;
  const [laid, setLaid] = useState<"over" | "whole" | "hidden">("over");
  const [cut, setCut] = useState(false);
  const whole = laid === "whole";
  const scrolls = content.kind === "text" ? text > room + 1 : whole;
  const swipes = onStep !== undefined;
  const down = scrolls || scrolled;
  const mirrored = theme.direction === "rtl";
  const { panHandlers, swiped } = useSwipe(
    swipes ? { onTurn: onStep, onDown: down ? undefined : onClose } : {},
    mirrored,
  );
  // The browser keeps the scrolling and zooming, and leaves the rest to the swipes.
  const touches = swipes && web && { touchAction: down ? "pan-y pinch-zoom" : "pinch-zoom" };
  const tapped = (left: boolean) => {
    if (swiped.current) swiped.current = false;
    else onStep?.(left === mirrored ? 1 : -1);
  };
  const step = (event: GestureResponderEvent) =>
    tapped(event.nativeEvent.locationX < width.current / 2);
  const { question, ...asking } = useNodeQuestion(
    store,
    content.kind === "image" ? content.image : null,
  );
  const captionText = (
    <Text variant="caption" tone="muted">
      {caption}
    </Text>
  );
  const picture = content.kind === "image" ? content.image : null;
  const speaks = () => {
    const kind = picture === null ? null : store.stateOf(picture).kind;
    return kind === "failed" || kind === "asks";
  };
  const covered = useSyncExternalStore(store.subscribe, speaks, speaks);
  const over =
    words === null || laid === "hidden" || covered ? undefined : (
      <PictureWords words={words} whole={whole} onCut={setCut} testID={`${testID}-words`} />
    );

  let inside: React.ReactElement;
  if (content.kind === "video") {
    inside = (
      <RecordingPlayer
        recording={content.recording}
        store={store}
        near={wanted}
        {...(over !== undefined && { over })}
        {...(drive !== undefined && {
          drive: { ...drive, onTap: (across) => tapped(across < 0.5) },
        })}
        {...(space !== null && {
          maxHeight: Math.max(0, space.height - theme.touch.min - 3 * theme.space.sm),
        })}
        testID={`${testID}-video`}
      />
    );
  } else if (content.kind === "image") {
    inside = (
      <>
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
        {over}
      </>
    );
  } else {
    inside = (
      <ScrollView
        // On a phone it would take the finger also where nothing scrolls.
        scrollEnabled={!swipes || scrolls || web}
        nestedScrollEnabled
        onContentSizeChange={(_, height) => setText(height)}
        style={{ ...touches }}
        contentContainerStyle={{ flexGrow: 1 }}
      >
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
  const about = content.kind !== "text" && (
    <View
      style={{
        flexDirection: "row",
        flexWrap: "wrap",
        alignItems: "center",
        gap: theme.space.sm,
      }}
    >
      <View style={{ flexGrow: 1, flexShrink: 1 }}>{captionText}</View>
      {swipes && words !== null && (cut || whole) && laid !== "hidden" && (
        <PillButton
          label={intl.formatMessage({ id: "stories.words.whole" })}
          expanded={whole}
          onPress={() => {
            if (!whole) drive?.onPlaying(false);
            setLaid(whole ? "over" : "whole");
          }}
        />
      )}
      {swipes && words !== null && (
        <PillButton
          label={intl.formatMessage({
            id: laid === "hidden" ? "stories.words.show" : "stories.words.hide",
          })}
          onPress={() => setLaid(laid === "hidden" ? "over" : "hidden")}
        />
      )}
    </View>
  );
  // As tall as its photo also where the width sets the size, so that the words
  // lie on the photo. A text and the controls of a video use the room below.
  const most = content.kind === "image" && space !== null ? (space.width * 16) / 9 : null;
  return (
    <>
      {advertising !== null && (
        <AdvertisingLabel
          text={advertising}
          payer={marks.paidBy?.id}
          testID={`${testID}-advertising`}
        />
      )}
      {cameBack !== null && (
        <MarkLine text={cameBack} page={authorPage} testID={`${testID}-came-back`} />
      )}
      {!scrolled && about}
      <View
        style={{
          flex: 1,
          flexBasis: 0,
          alignItems: "center",
          paddingBottom: theme.space.sm,
          ...(swipes && {
            minHeight: Math.min(PREVIEW_HEIGHT, most ?? PREVIEW_HEIGHT) + theme.space.sm,
          }),
        }}
        onLayout={(event) => setSpace(event.nativeEvent.layout)}
      >
        <View
          role="region"
          aria-label={said === null ? label : `${said}, ${label}`}
          testID={testID}
          style={{
            height:
              space === null
                ? "100%"
                : Math.max(
                    0,
                    Math.min(space.height - theme.space.sm, most ?? Number.POSITIVE_INFINITY),
                  ),
            maxWidth: "100%",
            aspectRatio: 9 / 16,
            backgroundColor: theme.colors.panel,
            borderRadius: theme.radius.panel,
            overflow: "hidden",
            ...touches,
          }}
          onLayout={(event) => {
            width.current = event.nativeEvent.layout.width;
            setRoom(event.nativeEvent.layout.height);
          }}
        >
          <View {...panHandlers} testID={`${testID}-swipe`} style={{ flex: 1 }}>
            <SurfaceProvider surface="panel">{inside}</SurfaceProvider>
          </View>
        </View>
      </View>
      {scrolled && about}
      {question !== null && <ScrollView style={{ flexGrow: 0 }}>{question}</ScrollView>}
    </>
  );
}

/** A story's picture, wanted from the store while `wanted` holds. */
function StoryPhoto({ wanted, ...props }: ComponentProps<typeof PostPhoto> & { wanted: boolean }) {
  useWanted(props.store, props.image, wanted);
  return <PostPhoto {...props} />;
}
