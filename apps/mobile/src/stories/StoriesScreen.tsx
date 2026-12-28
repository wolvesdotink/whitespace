import {
  IconButton,
  Notice,
  PillButton,
  Text,
  useAccessibilitySetting,
  useTheme,
} from "@whitespace/ui";
import { useIsFocused, useRouter } from "expo-router";
import { type ComponentRef, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { Platform, type Pressable, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { BottomBar } from "../components/BottomBar";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { FieldScroll, type Scroller } from "../components/keyboard";
import { ProblemNotice } from "../components/ProblemNotice";
import { KeepStep } from "../highlights/KeepStep";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { MESSAGES_OFFERED } from "../messages/offered";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Role } from "../organisations/api";
import { edits } from "../organisations/voiceMenu";
import { advertisingOf } from "../page/advertising";
import { LikeControl, useLatest, useShown } from "../page/LikeControl";
import { nameOf } from "../people/PeopleList";
import { publishedByHref, reportStoryHref, storyLikersHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { type AccountApi, isAccountId, type Story } from "../session/controller";
import type { Problem } from "../session/problems";
import { ShareButton } from "../share/ShareButton";
import { readByline, storesFor, useSnapshot } from "../state/accountStores";
import { highlightOf } from "../state/highlights";
import { OwnViews } from "../views/OwnViews";
import { useSeen } from "../views/useSeen";
import { AskedStep } from "./AskedStep";
import { type AdvanceStory, IMAGE_STORY_MS, readingTimeMs, useAdvance } from "./advance";
import { StoryAnswer } from "./StoryAnswer";
import { StoryFrame } from "./StoryFrame";
import { StoryMention } from "./StoryMention";
import { useShownStories } from "./useStories";

type Read =
  | { readonly kind: "loading" }
  | { readonly kind: "error"; readonly problem: Problem }
  /** The hub serves no profile for the account: none exists, or it was deleted. */
  | { readonly kind: "missing" }
  | {
      readonly kind: "ready";
      readonly name: string;
      /** Whether that is a person, who can be answered, and not an organisation. */
      readonly person: boolean;
      /** Oldest first, as they verified when the screen read them. */
      readonly stories: readonly Story[];
      readonly failed: boolean;
      /** The ids of those this version cannot show. */
      readonly unsupported: readonly string[];
    };

const NONE: readonly Story[] = [];
const web = Platform.OS === "web";

/**
 * An account's live stories, full screen, one at a time, oldest first:
 * only those the client core verified, and each only until it stops by
 * the protocol's rule, also while it is on screen. Next, previous and
 * close are buttons; a tap on the end half of the story goes on, on the
 * start half back, and swipes on the frame do the same (`StoryFrame`). Each story also moves on by itself after its time,
 * unless paused. An image story's time starts when its picture shows
 * and stands still while it loads or after it failed. A video story
 * starts without sound, as the text and image stories start their time,
 * and moves on when it ends. After the last
 * story the screen closes. The device remembers that a story was opened,
 * for the story row's ring (`OpenedStories`), a story that this version cannot show once it says so,
 * and reports that it was seen with other stories, later (`SeenStore`).
 * Nothing is sent when it moves on.
 *
 * On the account's own stories, and on those of an organisation where its
 * `role` is editor or more, "Delete story" deletes the one on screen
 * after a question. The next story shows then, or the one before it, with
 * focus on the heading; after the last one the screen closes to the own
 * profile. The announcements say that the story is deleted, and the
 * profile shows it. From the organisation's, an editor also finds how often
 * the one on screen was viewed, and an admin or owner who published it.
 *
 * "Answer" on another person's story opens the field of `StoryAnswer`. While
 * it is open the viewer stands still, and a story that ends gives way to a
 * sentence and not to the next one.
 *
 * On another account's stories, "Report" asks about the one on screen and
 * then opens the form over the viewer. While a screen covers it, the viewer
 * stands still: no story moves on, none counts as opened, and what ended
 * meanwhile is said when the person is back.
 *
 * Where the story would get too low to see, the screen scrolls above the bar,
 * and the story stands before what belongs to it.
 *
 * The heart in the bar likes the story on screen, if it is not the person's
 * own; under an own one a button leads to who likes it, and one keeps it on
 * the profile as a highlight.
 */
export function StoriesScreen({
  api,
  account,
  role = null,
  first,
}: {
  api: AccountApi;
  account: string;
  role?: Role | null;
  /** The story to begin with, by id, instead of the oldest. */
  first?: string;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const linkTo = useLinkTo();
  const own = account === api.account;
  const leave = useLeave(own ? "/profile" : "/");
  const focused = useIsFocused();
  const inView = useLatest(focused);
  const router = useRouter();
  const { announcer, opened, images, storyLikes, archive, highlights, keeper } = storesFor(api);
  const kept = useSnapshot(archive);
  const row = useSnapshot(highlights);
  useEffect(() => {
    if (!own) return;
    void archive.read();
    void highlights.load();
  }, [own, archive, highlights]);
  const [read, setRead] = useState<Read>({ kind: "loading" });
  const [attempt, setAttempt] = useState(0);
  // The story the person went to; `null` shows the first.
  const [chosen, setChosen] = useState<string | null>(first ?? null);
  const next = useRef<ComponentRef<typeof Pressable>>(null);
  const close = useRef<ComponentRef<typeof Pressable>>(null);
  const start = useRef<FocusTarget>(null);
  const page = useRef<Scroller>(null);
  // How tall the room above the bar and what stands in it are.
  const [room, setRoom] = useState(0);
  const [tall, setTall] = useState(0);
  const scrolled = tall > room + 1;
  // The person's "Pause" or "Play"; `null` follows the system's settings.
  const [playing, setPlaying] = useState<boolean | null>(null);
  const reduceMotion = useAccessibilitySetting("reduceMotion");
  const screenReader = useAccessibilitySetting("screenReader", !web);

  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    if (!isAccountId(account)) {
      setRead({ kind: "missing" });
      return;
    }
    const stop = new AbortController();
    void Promise.all([readByline(api, account), api.readStories(account, stop.signal)]).then(
      ([author, stories]) => {
        if (!author.ok) setRead({ kind: "error", problem: author.problem });
        else if (!stories.ok) setRead({ kind: "error", problem: stories.problem });
        else if (author.value.kind === "none") setRead({ kind: "missing" });
        else {
          const name = nameOf(author.value, intl);
          const person = author.value.kind === "profile";
          setRead({ kind: "ready", name, person, ...stories.value });
        }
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
  const answer = useConfirmation();
  const answering = answer.confirming;
  // The person still answers a story that is no longer on screen.
  const over = answering && story?.id !== chosen;

  // The first story becomes the chosen one, so its end is noticed too. A
  // story that stopped on screen gives way to the next, and says so.
  const shownId = story?.id;
  const advertising = story === undefined ? null : advertisingOf(story, intl);
  // A story counts as opened once it is on screen: after the render that
  // drew it was committed. Only this device keeps that.
  useEffect(() => {
    if (focused && !over && shownId !== undefined) opened.open(shownId);
  }, [focused, over, shownId, opened]);
  const unsupported = read.kind === "ready" ? read.unsupported : null;
  useEffect(() => {
    if (focused) for (const id of unsupported ?? []) opened.open(id);
  }, [focused, unsupported, opened]);
  useEffect(() => {
    if (!focused || over || shownId === undefined || shownId === chosen) return;
    setChosen(shownId);
    if (chosen === null) return;
    if (advertising !== null) announcer.say("stories.endedNextAdvertising", { label: advertising });
    else announcer.say("stories.endedNext");
  }, [focused, over, shownId, chosen, announcer, advertising]);
  // Focus on a video's own controls goes with it when the next story comes.
  const before = useRef(shownId);
  useEffect(() => {
    if (before.current !== undefined && shownId !== undefined) refocus(next.current);
    before.current = shownId;
  }, [shownId]);
  // The next story begins where it can be seen.
  useEffect(() => {
    if (!over && shownId !== undefined) page.current?.scrollTo({ y: 0, animated: false });
  }, [over, shownId]);
  // The buttons left with the last story; its sentence and Close stay,
  // and the sentence is said.
  useEffect(() => {
    if (!focused || over || endedFor === null) return;
    refocus(close.current);
    announcer.say("stories.ended", { name: isolate(endedFor) });
  }, [focused, over, endedFor, announcer]);

  const go = (step: 1 | -1, button = false) => {
    const target = shown[index + step];
    if (target === undefined) {
      if (step === 1) leave();
      return;
    }
    setChosen(target.id);
    // At the first story Previous turns off, so its focus goes to Next.
    if (button && index + step === 0) focus(next.current);
    const ago = agoOf(api, target, intl);
    const label = advertisingOf(target, intl);
    if (label !== null) {
      announcer.say("stories.shownAdvertising", { ago, label });
    } else announcer.say("stories.shown", { ago });
  };

  // Paused while reduced motion or a screen reader is on, or not reported
  // yet. Browsers do not say whether a screen reader runs, and
  // react-native-web answers yes, so the web goes by reduced motion alone.
  const still = reduceMotion !== false || (!web && screenReader !== false);
  const paused = playing === null ? still : !playing;
  // "Play" where the system asks for stillness is the person's word against
  // it; elsewhere it follows the system again, so a setting turned on later
  // still pauses the viewer.
  const play = (plays: boolean) => setPlaying(plays ? (still ? true : null) : false);

  // The image store alone knows whether the picture shows, so a story whose
  // picture it still holds from before is ready at once.
  const picture = story?.content.kind === "image" ? story.content.image : null;
  const pictureShows = () => picture === null || images.stateOf(picture).kind === "shown";
  const ready = useSyncExternalStore(images.subscribe, pictureShows, pictureShows);
  const advanceStory: AdvanceStory | undefined =
    // A video says itself when it ends.
    story === undefined || story.content.kind === "video"
      ? undefined
      : {
          id: story.id,
          ms:
            story.content.kind === "text"
              ? readingTimeMs(story.content.text)
              : Math.max(IMAGE_STORY_MS, readingTimeMs(story.content.words?.text ?? "")),
          ready,
        };
  useAdvance(advanceStory, paused || answering || !focused, () => go(1));
  useSeen(api, "stories", ready && !over && account !== api.account ? shownId : undefined);

  const deleteStory = async (id: string) => {
    const answer = await api.deleteStory(id, own ? undefined : account);
    if (!answer.ok) return answer;
    // Tried again, the hub answers as before.
    const dropped = own ? await archive.remove(id) : answer;
    if (!dropped.ok) return dropped;
    announcer.say("stories.deleted");
    const after = shown[index + 1] ?? shown[index - 1];
    // Closed or covered by another page meanwhile, the viewer leaves nothing.
    if (after === undefined && inView.current && start.current !== null) {
      leave();
      return answer;
    }
    setRead((current) =>
      current.kind === "ready"
        ? { ...current, stories: current.stories.filter((candidate) => candidate.id !== id) }
        : current,
    );
    setChosen(after?.id ?? null);
    // The control left with its story.
    focus(start.current);
    return answer;
  };
  const endMention = async (id: string) => {
    const answer = await api.endStoryMention(id);
    if (!answer.ok) return answer;
    announcer.say("stories.mention.ended");
    setRead((current) =>
      current.kind === "ready"
        ? {
            ...current,
            stories: current.stories.map((one) =>
              one.id === id ? { ...one, mentioned: null } : one,
            ),
          }
        : current,
    );
    // The control left with the name.
    if (inView.current) focus(start.current);
    return answer;
  };

  const likeable = story !== undefined && story.account !== api.account ? story.id : null;
  useShown(storyLikes, likeable === null ? [] : [likeable]);

  const held = own && kept.kind === "ready" && kept.stories.some(({ id }) => id === story?.id);

  const isHighlight = own && story !== undefined && highlightOf(story, row.items) !== undefined;

  // The shared story ended, or it was deleted or removed: another one shows in its place.
  const sentGone =
    first !== undefined &&
    read.kind === "ready" &&
    !read.unsupported.includes(first) &&
    all.every(({ id }) => id !== first);

  const share = story !== undefined && (
    <ShareButton story={story.id} account={account} onAsk={() => setPlaying(false)} />
  );

  const name = read.kind === "ready" ? read.name : null;
  let body: React.ReactElement | null;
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
      // The sentence for no story would be false beside a story that this
      // version cannot show.
      body =
        over || (story === undefined && !ended && read.unsupported.length > 0) ? null : story ===
          undefined ? (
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
            key={`frame-${story.id}`}
            content={story.content}
            advertised={story}
            {...(!answering && { onStep: go })}
            drive={{
              playing: !paused && !answering,
              onPlaying: play,
              onEnd: () => {
                if (!answering) go(1);
              },
            }}
            store={images}
            wanted={focused}
            caption={intl.formatMessage(
              { id: "stories.published" },
              { ago: agoOf(api, story, intl) },
            )}
            label={intl.formatMessage({ id: "stories.story" }, { name: isolate(read.name) })}
            onClose={leave}
            scrolled={scrolled}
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
      <FieldScroll
        ref={page}
        testID="stories-page"
        // On a phone it would take the finger also where nothing scrolls.
        scrollEnabled={scrolled || web}
        onLayout={(event) => setRoom(event.nativeEvent.layout.height)}
        onContentSizeChange={(_, height) => setTall(height)}
        contentContainerStyle={{
          flexGrow: 1,
          gap: theme.space.md,
          paddingHorizontal: theme.layout.gutter,
          width: "100%",
          maxWidth: theme.layout.maxContentWidth,
          alignSelf: "center",
        }}
      >
        <View ref={start} tabIndex={-1} testID="stories-start">
          <Text variant="title" role="heading" numberOfLines={1}>
            {name ?? intl.formatMessage({ id: "stories.title" })}
          </Text>
        </View>
        {read.kind === "ready" && read.failed && (
          <Notice testID="stories-failed" text={intl.formatMessage({ id: "stories.failed" })} />
        )}
        {read.kind === "ready" && read.unsupported.length > 0 && (
          <Notice
            testID="stories-unsupported"
            text={intl.formatMessage({ id: "stories.unsupported" })}
          />
        )}
        {own && story !== undefined && archive.missed(story.id) && (
          <Notice
            testID="story-not-kept"
            size="caption"
            text={intl.formatMessage({ id: "stories.notKept" })}
          />
        )}
        {sentGone && index === 0 && (
          <Notice
            testID="stories-sent-gone"
            size="caption"
            text={intl.formatMessage({ id: "stories.sentGone" }, { name: isolate(read.name) })}
          />
        )}
        {body}
        {answering && chosen !== null && name !== null && (
          <StoryAnswer
            api={api}
            account={account}
            name={isolate(name)}
            story={chosen}
            ended={over}
            onClose={answer.cancel}
          />
        )}
        {!answering && story?.mentioned != null && (
          <StoryMention
            key={`mention-${story.id}`}
            api={api}
            account={story.mentioned}
            onAsk={() => setPlaying(false)}
            onEnd={() => endMention(story.id)}
          />
        )}
        {(own || edits(role)) && !answering && story !== undefined && (
          <View style={{ gap: theme.space.sm }}>
            {own && <OwnViews key={`views-${story.id}`} api={api} kind="stories" id={story.id} />}
            {own && (
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
                <PillButton
                  label={intl.formatMessage({ id: "storyLikers.open" })}
                  onPress={() => router.push(storyLikersHref(story.id))}
                />
                {share}
                <View style={{ maxWidth: "100%", justifyContent: "center" }}>
                  <KeepStep
                    key={`keep-${story.id}`}
                    api={api}
                    is={isHighlight}
                    video={story.content.kind === "video"}
                    words={story.content.kind !== "text" && story.content.words !== null}
                    mention={story.mentioned !== null}
                    onAsk={() => setPlaying(false)}
                    keep={() => keeper.keepLive(story)}
                  />
                </View>
              </View>
            )}
            <AskedStep
              key={`delete-${story.id}`}
              label={intl.formatMessage({ id: "stories.delete" })}
              question={[
                intl.formatMessage({ id: "stories.deleteConfirm" }),
                ...(held ? [intl.formatMessage({ id: "stories.deleteKept" })] : []),
                ...(isHighlight ? [intl.formatMessage({ id: "highlights.staysAfterStory" })] : []),
              ].join(" ")}
              onAsk={() => setPlaying(false)}
              onGo={() => deleteStory(story.id)}
            />
          </View>
        )}
        {!own && edits(role) && !answering && story !== undefined && (
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            <PillButton
              {...linkTo(storyLikersHref(story.id, account))}
              label={intl.formatMessage({ id: "storyLikers.voiceTitle" })}
            />
            {(role === "admin" || role === "owner") && (
              <PillButton
                {...linkTo(publishedByHref("story", story.id, account))}
                label={intl.formatMessage({ id: "publishedBy.title" })}
              />
            )}
          </View>
        )}
        {!own && !answering && read.kind === "ready" && story !== undefined && (
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            {MESSAGES_OFFERED && read.person && (
              <PillButton
                ref={answer.trigger}
                label={intl.formatMessage({ id: NAMED_LABELS.answerStory.label })}
                name={intl.formatMessage(
                  { id: NAMED_LABELS.answerStory.name },
                  { name: isolate(read.name) },
                )}
                onPress={answer.ask}
              />
            )}
            <ReportStory
              id={story.id}
              author={read.name}
              mention={story.mentioned === api.account}
              onAsk={() => setPlaying(false)}
            />
            {share}
          </View>
        )}
      </FieldScroll>
      <BottomBar testID="stories-actions">
        <IconButton
          ref={close}
          icon="close"
          label={intl.formatMessage({ id: "stories.close" })}
          onPress={leave}
        />
        {!answering && likeable !== null && <LikeControl store={storyLikes} id={likeable} />}
        {!answering && story !== undefined && (
          <View
            style={{
              flexDirection: "row",
              flexWrap: "wrap",
              flexShrink: 1,
              marginStart: "auto",
              gap: theme.space.sm,
            }}
          >
            <PillButton
              label={intl.formatMessage({ id: paused ? "stories.play" : "stories.pause" })}
              onPress={() => play(paused)}
            />
            <View style={{ flexDirection: "row", gap: theme.space.xs }}>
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
          </View>
        )}
      </BottomBar>
    </View>
  );
}

/**
 * "Report" for the story on screen. It asks before it opens the form: the
 * viewer can move on just before the press, so the person sees, paused,
 * which story they report. A question about a story that left the screen
 * closes.
 */
function ReportStory({
  id,
  author,
  mention,
  onAsk,
}: {
  id: string;
  author: string;
  /** Whether it mentions the reader, so that the form begins with words about that. */
  mention: boolean;
  onAsk: () => void;
}) {
  const intl = useIntl();
  const router = useRouter();
  const { confirming, ask, cancel, close, trigger } = useConfirmation(id);
  const label = intl.formatMessage({ id: NAMED_LABELS.reportStory.label });
  return confirming ? (
    // In the row beside "Answer" the question would be as wide as its longest line.
    <View style={{ width: "100%" }}>
      <Confirm
        question={intl.formatMessage({ id: "report.storyConfirm" })}
        confirmLabel={label}
        cancelLabel={intl.formatMessage({ id: "common.cancel" })}
        onConfirm={() => {
          // Closed first, so a second press opens no second form.
          close();
          router.push(reportStoryHref(id, mention));
        }}
        onCancel={cancel}
      />
    </View>
  ) : (
    <View style={{ flexDirection: "row" }}>
      <PillButton
        ref={trigger}
        label={label}
        name={intl.formatMessage({ id: NAMED_LABELS.reportStory.name }, { name: isolate(author) })}
        onPress={() => {
          onAsk();
          ask();
        }}
      />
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
