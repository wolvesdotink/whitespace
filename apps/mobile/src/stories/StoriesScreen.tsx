import {
  IconButton,
  Notice,
  SurfaceProvider,
  Text,
  textPostLayout,
  useTheme,
} from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { Pressable, ScrollView, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { BottomBar } from "../components/BottomBar";
import { focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useLeave } from "../people/useLeave";
import { type AccountApi, isAccountId, type Story } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { useShownStories } from "./useStories";

type Read =
  | { readonly kind: "loading" }
  | { readonly kind: "error"; readonly problem: Problem }
  /** The hub serves no profile for the account: none exists, or it was deleted. */
  | { readonly kind: "missing" }
  | {
      readonly kind: "ready";
      readonly name: string;
      /** Oldest first, as they verified when the screen read them. */
      readonly stories: readonly Story[];
      readonly failed: boolean;
    };

const NONE: readonly Story[] = [];

/**
 * An account's live stories, full screen, one at a time, oldest first:
 * only those the client core verified, and each only until it stops by
 * the protocol's rule, also while it is on screen. Next, previous and
 * close are buttons; a tap on the end half of the story goes on, on the
 * start half back. After the last story the screen closes. Nothing is sent
 * when a story shows, and nothing about what was seen is kept.
 */
export function StoriesScreen({ api, account }: { api: AccountApi; account: string }) {
  const intl = useIntl();
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const leave = useLeave();
  const { announcer } = storesFor(api);
  const [read, setRead] = useState<Read>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  // The story the person went to; `null` shows the first.
  const [chosen, setChosen] = useState<string | null>(null);
  const next = useRef<ComponentRef<typeof Pressable>>(null);
  const close = useRef<ComponentRef<typeof Pressable>>(null);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    if (!isAccountId(account)) {
      setRead({ kind: "missing" });
      return;
    }
    const stop = new AbortController();
    void Promise.all([api.readProfileOf(account), api.readStories(account, stop.signal)]).then(
      ([profile, stories]) => {
        if (!profile.ok) setRead({ kind: "error", problem: profile.problem });
        else if (!stories.ok) setRead({ kind: "error", problem: stories.problem });
        else if (profile.value === null) setRead({ kind: "missing" });
        else setRead({ kind: "ready", name: profile.value.display_name, ...stories.value });
      },
    );
    return () => stop.abort();
  }, [api, account, attempt]);

  const all = read.kind === "ready" ? read.stories : NONE;
  const shown = useShownStories(api, all);
  // The story on screen: the one chosen while it shows; once it stopped,
  // the next one that still shows. Stories stop in the order they came,
  // so nothing before it is left.
  const at = chosen === null ? -1 : all.findIndex((story) => story.id === chosen);
  const story =
    chosen === null
      ? shown[0]
      : shown.find((candidate) => candidate.id === chosen || all.indexOf(candidate) > at);
  const index = story === undefined ? -1 : shown.indexOf(story);
  // The account's name once the last story stopped on screen.
  const endedFor =
    read.kind === "ready" && story === undefined && chosen !== null ? read.name : null;
  const ended = endedFor !== null;

  // The first story becomes the chosen one, so its end is noticed too. A
  // story that stopped on screen gives way to the next, and says so.
  const shownId = story?.id;
  useEffect(() => {
    if (shownId === undefined || shownId === chosen) return;
    setChosen(shownId);
    if (chosen !== null) announcer.say("stories.endedNext");
  }, [shownId, chosen, announcer]);
  // The buttons left with the last story; its sentence and Close stay,
  // and the sentence is said.
  useEffect(() => {
    if (endedFor === null) return;
    refocus(close.current);
    announcer.say("stories.ended", { name: isolate(endedFor) });
  }, [endedFor, announcer]);

  const go = (step: 1 | -1, button = false) => {
    const target = shown[index + step];
    if (target === undefined) {
      if (step === 1) leave();
      return;
    }
    setChosen(target.id);
    // At the first story Previous turns off, so its focus goes to Next.
    if (button && index + step === 0) focus(next.current);
    announcer.say("stories.shown", { ago: agoOf(api, target, intl) });
  };

  const name = read.kind === "ready" ? read.name : null;
  let body: React.ReactElement;
  switch (read.kind) {
    case "loading":
      body = (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "stories.loading" })}
        </Text>
      );
      break;
    case "error":
      body = (
        <ProblemNotice
          problem={read.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => {
              setRead({ kind: "loading" });
              setAttempt((n) => n + 1);
            },
          }}
        />
      );
      break;
    case "missing":
      body = <Text aria-live="polite">{intl.formatMessage({ id: "stories.missing" })}</Text>;
      break;
    case "ready":
      body =
        story === undefined ? (
          // The sentence takes over the loading sentence's live region. After a
          // story ended, the frame was here, so the announcer says it.
          <Text aria-live={ended ? undefined : "polite"} testID="stories-none">
            {intl.formatMessage(
              { id: ended ? "stories.ended" : "stories.none" },
              { name: isolate(read.name) },
            )}
          </Text>
        ) : (
          <StoryFrame
            story={story}
            onStep={go}
            caption={intl.formatMessage(
              { id: "stories.published" },
              { ago: agoOf(api, story, intl) },
            )}
            label={intl.formatMessage({ id: "stories.story" }, { name: isolate(read.name) })}
          />
        );
      break;
  }

  return (
    <View
      style={{
        flex: 1,
        backgroundColor: theme.colors.frame,
        paddingTop: insets.top + theme.space.md,
      }}
      testID="stories"
    >
      <View
        style={{
          flex: 1,
          gap: theme.space.md,
          paddingHorizontal: theme.layout.gutter,
          width: "100%",
          maxWidth: theme.layout.maxContentWidth,
          alignSelf: "center",
        }}
      >
        <Text variant="title" role="heading" numberOfLines={1}>
          {name ?? intl.formatMessage({ id: "stories.title" })}
        </Text>
        {read.kind === "ready" && read.failed && (
          <Notice testID="stories-failed" text={intl.formatMessage({ id: "stories.failed" })} />
        )}
        {body}
      </View>
      <BottomBar testID="stories-actions">
        <IconButton
          ref={close}
          icon="close"
          label={intl.formatMessage({ id: "stories.close" })}
          onPress={leave}
        />
        {story !== undefined && (
          <View style={{ flexDirection: "row", marginStart: "auto", gap: theme.space.sm }}>
            <IconButton
              icon="back"
              label={intl.formatMessage({ id: "stories.previous" })}
              onPress={() => go(-1, true)}
              disabled={index <= 0}
            />
            <IconButton
              ref={next}
              icon="forward"
              label={intl.formatMessage({ id: "stories.next" })}
              onPress={() => go(1)}
            />
          </View>
        )}
      </BottomBar>
    </View>
  );
}

/**
 * One story in the 9:16 frame, its text in the layout a text post of its
 * length gets. A long text scrolls inside the frame. A tap on the end half
 * goes on, on the start half back; the buttons below do the same for a
 * keyboard and a screen reader, so the frame is no control of its own.
 */
function StoryFrame({
  story,
  caption,
  label,
  onStep,
}: {
  story: Story;
  caption: string;
  label: string;
  onStep: (step: 1 | -1) => void;
}) {
  const theme = useTheme();
  const width = useRef(0);
  const layout = textPostLayout(story.text);
  return (
    <View style={{ flex: 1, alignItems: "center", paddingBottom: theme.space.sm }}>
      <View
        role="region"
        aria-label={label}
        testID="story"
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
                onStep(start === (theme.direction === "rtl") ? 1 : -1);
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
              <Text variant={layout === "display" ? "display" : "body"}>{story.text}</Text>
            </Pressable>
          </ScrollView>
        </SurfaceProvider>
      </View>
    </View>
  );
}

/** How long ago the hub published `story`, by the clock that decides its end. */
function agoOf(api: AccountApi, story: Story, intl: IntlShape): string {
  const minutes = Math.max(0, Math.floor((api.storyTime() - story.publishedAt) / 60));
  if (minutes < 1) return intl.formatMessage({ id: "stories.justNow" });
  if (minutes < 60) return intl.formatMessage({ id: "stories.minutesAgo" }, { minutes });
  return intl.formatMessage({ id: "stories.hoursAgo" }, { hours: Math.floor(minutes / 60) });
}
