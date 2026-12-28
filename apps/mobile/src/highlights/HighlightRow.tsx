import {
  excerptOf,
  linkPressable,
  Photo,
  PillButton,
  SurfaceProvider,
  Text,
  useTheme,
} from "@whitespace/ui";
import { type Ref, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useIntl } from "react-intl";
import { Pressable, ScrollView, View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import type { PostImage } from "../images/read";
import { Section } from "../members/Section";
import { useLinkTo } from "../navigation/useLinkTo";
import { useWanted } from "../page/PostImages";
import { commentsHref } from "../people/routes";
import type { Post } from "../session/controller";
import type { Problem } from "../session/problems";
import { useSnapshot } from "../state/accountStores";
import type { ImageStore } from "../state/images";
import type { PagedList } from "../state/pagedList";

/** How many the row shows at first, and how many more each press adds: each photo is a download. */
const STEP = 6;
/** The width of a preview, in the 9:16 frame of a story. */
const WIDTH = 96;
/** The most characters that a preview draws and a screen reader says of one. */
const EXCERPT = 90;

type Highlight = Extract<Post, { kind: "text" }>;

/**
 * The highlights of a person on their profile, newest first, in a row that
 * scrolls sideways. Each leads to its own page. It takes no room without
 * any, and says no number. The screen that shows it loads `list`.
 */
export function HighlightRow({
  list,
  images,
  active,
}: {
  list: PagedList<Post>;
  images: ImageStore;
  /** Whether its screen is open, so that the photos load. */
  active: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { first, items } = useSnapshot(list);
  const [most, setMost] = useState(STEP);
  const start = useRef<FocusTarget>(null);
  const landing = useRef<FocusTarget>(null);
  useEffect(() => {
    if (most > STEP) refocus(landing.current);
  }, [most]);
  // What failed stays while "Try again" runs, so that its button keeps the focus.
  const [retried, setRetried] = useState<Problem | null>(null);
  const failed = first.kind === "error" ? first.problem : retried;
  if (items.length === 0 && failed === null) return null;
  const retry = async () => {
    setRetried(failed);
    await list.refresh();
    setRetried(null);
    refocus(start.current);
  };
  const shown = items.filter((post) => post.kind === "text");
  return (
    <Section title={intl.formatMessage({ id: "highlights.title" })} start={start}>
      {items.length === 0 && failed !== null && (
        <ProblemNotice
          problem={failed}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void retry(),
            disabled: retried !== null,
          }}
        />
      )}
      {shown.length < items.length && (
        <Text variant="caption" tone="muted" testID="highlights-failed">
          {intl.formatMessage({ id: "highlights.failed" })}
        </Text>
      )}
      {shown.length > 0 && (
        <ScrollView
          testID="highlights"
          horizontal
          showsHorizontalScrollIndicator={false}
          contentContainerStyle={{ gap: theme.space.sm, alignItems: "center" }}
        >
          <View
            role="list"
            aria-label={intl.formatMessage({ id: "highlights.title" })}
            style={{ flexDirection: "row", gap: theme.space.sm }}
          >
            {shown.slice(0, most).map((post, index) => (
              <View key={post.id} role="listitem">
                <Preview
                  post={post}
                  images={images}
                  active={active}
                  hold={index === most - STEP ? landing : undefined}
                />
              </View>
            ))}
          </View>
          {shown.length > most && (
            <PillButton
              label={intl.formatMessage({ id: "highlights.more" })}
              onPress={() => setMost(most + STEP)}
            />
          )}
        </ScrollView>
      )}
    </Section>
  );
}

function Preview({
  post,
  images,
  active,
  hold,
}: {
  post: Highlight;
  images: ImageStore;
  active: boolean;
  hold: Ref<FocusTarget> | undefined;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const media = post.parts.find((part) => part.kind === "image" || part.kind === "recording");
  // A video stands as its poster and plays on its page, so a profile plays nothing by itself.
  const recording = media?.kind === "recording" ? media.recording : null;
  const poster = typeof recording?.picture === "string" ? null : (recording?.picture ?? null);
  const image = media?.kind === "image" ? media.image : poster;
  const texts = post.parts.flatMap((part) => (part.kind === "text" ? part.text : []));
  const video = recording?.medium === "video";
  const described = (media?.kind === "image" ? media.image : recording)?.altText;
  const what = excerptOf(described || texts.join(" "), EXCERPT);
  const date = intl.formatDate(new Date(post.publishedAt * 1000), { dateStyle: "medium" });
  const words = (
    <View
      style={{
        height: (WIDTH * 16) / 9,
        justifyContent: "center",
        padding: theme.space.md,
        borderRadius: theme.radius.card,
        backgroundColor: theme.colors.panel,
      }}
    >
      <SurfaceProvider surface="panel">
        <Text variant="caption" numberOfLines={7}>
          {what}
        </Text>
      </SurfaceProvider>
    </View>
  );
  return (
    <Pressable
      ref={hold}
      testID="highlight"
      {...linkPressable(linkTo(commentsHref(post.id, post.author)))}
      aria-label={intl.formatMessage(
        { id: what === "" ? "highlights.openUnnamed" : "highlights.open" },
        { what, date, video: `${video}` },
      )}
      style={{ width: WIDTH }}
    >
      {image === null ? (
        words
      ) : (
        <PhotoPreview image={image} images={images} active={active}>
          {words}
        </PhotoPreview>
      )}
      {video && (
        <Text variant="caption" tone="muted" aria-hidden>
          {intl.formatMessage({ id: "highlights.video" })}
        </Text>
      )}
    </Pressable>
  );
}

/** The photo, or `children` where it does not show by itself: it failed, or it asks first. The page of the post says why. */
function PhotoPreview({
  image,
  images,
  active,
  children,
}: {
  image: PostImage;
  images: ImageStore;
  active: boolean;
  children: React.ReactElement;
}) {
  useWanted(images, image, active);
  const read = () => images.stateOf(image);
  const state = useSyncExternalStore(images.subscribe, read, read);
  if (state.kind === "failed" || state.kind === "asks") return children;
  const { hints } = image;
  return (
    <View aria-hidden importantForAccessibility="no-hide-descendants">
      <Photo
        ratio={9 / 16}
        label=""
        {...(hints !== null && {
          placeholder: { blurhash: hints.blurhash, color: hints.dominantColour },
        })}
        {...(state.kind === "shown" && { uri: state.uri })}
      />
    </View>
  );
}
