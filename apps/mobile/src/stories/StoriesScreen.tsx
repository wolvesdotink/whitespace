import {
  IconButton,
  Notice,
  PillButton,
  Stage,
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
import { formatBytes } from "../footprint/format";
import { KeepStep } from "../highlights/KeepStep";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { MESSAGES_OFFERED } from "../messages/offered";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Role } from "../organisations/api";
import { edits } from "../organisations/voiceMenu";
import { marksOf } from "../page/cameBack";
import { LikeControl, useLatest, useShown } from "../page/LikeControl";
import { PageAvatar } from "../page/PageAvatar";
import { bylineOf, nameOf } from "../people/PeopleList";
import { pageHref, publishedByHref, reportStoryHref, storyLikersHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import { type AccountApi, isAccountId, type Story } from "../session/controller";
import { type Problem, pageRefusal } from "../session/problems";
import { ShareButton } from "../share/ShareButton";
import { type Byline, bylinesOf, readByline, storesFor, useSnapshot } from "../state/accountStores";
import { highlightOf } from "../state/highlights";
import { KEPT_VIDEO_MAX_BYTES } from "../state/storyArchive";
import { useStageEdge } from "../theme/navigation";
import { OwnViews } from "../views/OwnViews";
import { useSeen } from "../views/useSeen";
import { AskedStep } from "./AskedStep";
import { type AdvanceStory, IMAGE_STORY_MS, readingTimeMs, useAdvance } from "./advance";
import { StoryAnswer } from "./StoryAnswer";
import { StoryFrame } from "./StoryFrame";
import { StoryMention } from "./StoryMention";
import { StoryProgress } from "./StoryProgress";
import { readStoriesInProject, useShownStories } from "./useStories";

type Read =
  | { readonly kind: "loading" }
  | { readonly kind: "error"; readonly problem: Problem }
  /** The hub serves no profile for the account: none exists, or it was deleted. */
  | { readonly kind: "missing" }
  | {
      readonly kind: "ready";
      /** Of the account, or of the project. */
      readonly name: string;
      /** The project they are in, or `null` for the stories of an account. */
      readonly project: ShownProject | null;
      /** What names each author. */
      readonly authors: ReadonlyMap<string, Byline>;
      /** Oldest first, as they verified when the screen read them. */
      readonly stories: readonly Story[];
      readonly failed: boolean;
      /** The ids of those this version cannot show. */
      readonly unsupported: readonly string[];
    };

/** What the viewer has to know of a project. */
type ShownProject = {
  /** Whether the reader is its owner or an admin, who take a story off it. */
  readonly manages: boolean;
  /** The reader's role in the organisation for which they act there, as the hub says it, or `null`. */
  readonly acts: Role | null;
  /**
   * Since when everybody reads what is sent there, in seconds since the Unix
   * epoch, or `null` while they do not. What was sent before stays with the
   * members, also once the project is public.
   */
  readonly openSince: number | null;
};

/**
 * The stories in the project `id`, as a member reads them, as whoever acts
 * there for `organisation` does, or as everybody does.
 */
async function readProject(
  api: AccountApi,
  id: string,
  organisation: string | null,
  signal: AbortSignal,
): Promise<Read> {
  const projects = organisation === null ? api.projects : api.projectsOf(organisation);
  const own = await projects.read(id);
  if (!own.ok && pageRefusal(own.problem) !== "not_found") {
    return { kind: "error", problem: own.problem };
  }
  const page = own.ok ? own : await api.projects.readPublicPage(id);
  if (!page.ok) {
    return pageRefusal(page.problem) === "not_found"
      ? { kind: "missing" }
      : { kind: "error", problem: page.problem };
  }
  // An address can claim any role, so what the organisation's stories offer asks the hub.
  const voice = own.ok && organisation !== null ? await api.organisations.read(organisation) : null;
  if (voice?.ok === false && pageRefusal(voice.problem) !== "not_found") {
    return { kind: "error", problem: voice.problem };
  }
  const answer = await readStoriesInProject(api, id, own.ok, signal);
  if (!answer.ok) return { kind: "error", problem: answer.problem };
  const authors = answer.value.stories.map(({ account }) => account);
  const { isPrivate, pageDown, publicAt, role } = own.ok
    ? own.value
    : { isPrivate: false, pageDown: false, publicAt: 0, role: "contributor" };
  return {
    kind: "ready",
    name: page.value.name,
    project: {
      manages: role !== "contributor",
      acts: voice?.ok ? voice.value.role : null,
      openSince: isPrivate || pageDown ? null : publicAt,
    },
    authors: await bylinesOf(api, authors),
    ...answer.value,
  };
}

const NONE: readonly Story[] = [];
const web = Platform.OS === "web";

/**
 * An account's live stories, full screen, one at a time, oldest first:
 * only those the client core verified, and each only until it stops by
 * the protocol's rule, also while it is on screen. Next, previous,
 * pause and close are buttons; a tap on the end half of the story goes on, on the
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
 * `role` is editor or more, in a project too, "Delete story" deletes the one on screen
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
 * "More", beside the close button, holds what is needed less often: hiding the
 * words, "Report", and what an organisation or a project's owner can do. The
 * story waits while it is open.
 *
 * On another account's stories, "Report" asks about the one on screen and
 * then opens the form over the viewer. While a screen covers it, the viewer
 * stands still: no story moves on, none counts as opened, and what ended
 * meanwhile is said when the person is back.
 *
 * Where the story would get too low to see, the screen scrolls above the bar,
 * and the story stands before what belongs to it.
 *
 * With `inProject` they are the stories in the project `account`, of several
 * authors, and a sentence under each says whose it is. What the screen offers
 * goes by who wrote the story on screen, who also reads there that one was
 * taken off the project. The project's owner and admins take
 * one of somebody else off the project, which deletes nothing. A story that
 * only the members read cannot be shared, and has no views.
 *
 * The heart in the bar likes the story on screen, if it is not the person's
 * own; under an own one a button leads to who likes it, and one keeps it on
 * the profile as a highlight.
 */
export function StoriesScreen(props: StoriesProps) {
  const focused = useIsFocused();
  useStageEdge(focused);
  return (
    <Stage>
      <StoriesViewer {...props} />
    </Stage>
  );
}

type StoriesProps = {
  api: AccountApi;
  /** An account's id, or with `inProject` a project's. */
  account: string;
  role?: Role | null;
  inProject?: boolean;
  /** For which organisation the account acts in that project, if it is no member itself. */
  organisation?: string | null;
  /** The story to begin with, by id, instead of the oldest. */
  first?: string;
};

export function StoriesViewer({
  api,
  account,
  role = null,
  inProject = false,
  organisation = null,
  first,
}: StoriesProps) {
  const intl = useIntl();
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const linkTo = useLinkTo();
  const leave = useLeave(account === api.account ? "/profile" : "/");
  const focused = useIsFocused();
  const inView = useLatest(focused);
  const { announcer, opened, images, storyLikes, archive, highlights, keeper, ownStories } =
    storesFor(api);
  const kept = useSnapshot(archive);
  const row = useSnapshot(highlights);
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
    if (inProject) {
      void readProject(api, account, organisation, stop.signal).then((now) => {
        if (!stop.signal.aborted) setRead(now);
      });
      return () => stop.abort();
    }
    void Promise.all([readByline(api, account), api.readStories(account, stop.signal)]).then(
      ([author, stories]) => {
        if (!author.ok) setRead({ kind: "error", problem: author.problem });
        else if (!stories.ok) setRead({ kind: "error", problem: stories.problem });
        else if (author.value.kind === "none") setRead({ kind: "missing" });
        else {
          const name = nameOf(author.value, intl);
          const authors = new Map([[account, author.value]]);
          setRead({ kind: "ready", name, project: null, authors, ...stories.value });
          if (account === api.account) ownStories.set(stories.value.stories);
        }
      },
    );
    return () => stop.abort();
  }, [api, account, inProject, organisation, attempt, ownStories]);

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
  const project = read.kind === "ready" ? read.project : null;
  // The account's name once the last story stopped on screen.
  const endedFor =
    read.kind === "ready" && story === undefined && chosen !== null ? read.name : null;
  const ended = endedFor !== null;
  const answer = useConfirmation();
  const answering = answer.confirming;
  // The person still answers a story that is no longer on screen.
  const over = answering && story?.id !== chosen;
  // What else there is to do about the story on screen. The story waits meanwhile.
  const more = useConfirmation(story?.id);
  const [wordless, setWordless] = useState<string | null>(null);
  // Whose story it is: the one on screen, or the one that the person still answers.
  const author = (inProject ? (over ? all[at] : story)?.account : undefined) ?? account;
  const own = author === api.account;
  // Whether it is by the organisation in which the account may do that.
  const acts = project === null ? role : project.acts;
  const speaks = edits(acts) && author === (inProject ? organisation : account);
  const byline = read.kind === "ready" ? read.authors.get(author) : undefined;
  const authorNameOf = (by: string) =>
    nameOf((read.kind === "ready" ? read.authors.get(by) : undefined) ?? { kind: "unknown" }, intl);
  const authorName = authorNameOf(author);
  const authorLine = byline && bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, author)));
  const authorPage = authorLine?.open;
  // Not one for the members of the project alone, or taken off: the hub counts
  // no view of it, and shows it to nobody else.
  const forEveryone =
    project === null ||
    (!story?.takenOff &&
      project.openSince !== null &&
      (story?.publishedAt ?? 0) > project.openSince);
  useEffect(() => {
    if (!own) return;
    void archive.read();
    void highlights.load();
  }, [own, archive, highlights]);

  // The first story becomes the chosen one, so its end is noticed too. A
  // story that stopped on screen gives way to the next, and says so.
  const shownId = story?.id;
  const marks = story === undefined ? null : marksOf(story, intl);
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
    if (inProject) {
      const name = isolate(authorName);
      if (marks !== null) {
        announcer.say("stories.project.endedNextAdvertising", { name, label: marks });
      } else announcer.say("stories.project.endedNext", { name });
    } else if (marks !== null) {
      announcer.say("stories.endedNextAdvertising", { label: marks });
    } else announcer.say("stories.endedNext");
  }, [focused, over, shownId, chosen, announcer, marks, inProject, authorName]);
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
    const label = marksOf(target, intl);
    if (target.takenOff) {
      if (label !== null) announcer.say("stories.project.shownOffAdvertising", { ago, label });
      else announcer.say("stories.project.shownOff", { ago });
    } else if (inProject) {
      const name = isolate(authorNameOf(target.account));
      if (label !== null) announcer.say("stories.project.shownAdvertising", { name, ago, label });
      else announcer.say("stories.project.shown", { name, ago });
    } else if (label !== null) {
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
  useAdvance(advanceStory, paused || answering || more.confirming || !focused, () => go(1));
  useSeen(api, "stories", ready && !over && !own && forEveryone ? shownId : undefined);

  const deleteStory = async (id: string) => {
    const answer = await api.deleteStory(id, own ? undefined : author);
    if (!answer.ok) return answer;
    // Tried again, the hub answers as before.
    const dropped = own ? await archive.remove(id) : answer;
    if (!dropped.ok) return dropped;
    announcer.say("stories.deleted");
    ownStories.drop(id);
    leaveOut(id);
    return answer;
  };
  const takeOff = async (id: string) => {
    const answer = await api.takeStoryOff(id, account, organisation);
    if (!answer.ok) return answer;
    announcer.say("stories.project.tookOff");
    leaveOut(id);
    return answer;
  };
  /** Goes on without the story `id`, or leaves after the last one. */
  const leaveOut = (id: string) => {
    const after = shown[index + 1] ?? shown[index - 1];
    // Closed or covered by another page meanwhile, the viewer leaves nothing.
    if (after === undefined && inView.current && start.current !== null) return leave();
    setRead((current) =>
      current.kind === "ready"
        ? { ...current, stories: current.stories.filter((candidate) => candidate.id !== id) }
        : current,
    );
    setChosen(after?.id ?? null);
    // The control left with its story.
    focus(start.current);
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

  const missed = story && archive.missed(story.id);

  const isHighlight = own && story !== undefined && highlightOf(story, row.items) !== undefined;

  // The shared story ended, or it was deleted or removed: another one shows in its place.
  const sentGone =
    first !== undefined &&
    read.kind === "ready" &&
    !read.unsupported.includes(first) &&
    all.every(({ id }) => id !== first);

  const words = story !== undefined && story.content.kind !== "text" ? story.content.words : null;
  const hidden = wordless !== null && wordless === story?.id;
  const waits = () => setPlaying(false);
  const takesOff = !own && author !== organisation && project?.manages === true;
  const offered = story !== undefined && !answering;
  const stands = paused || more.confirming;

  const canAnswer = MESSAGES_OFFERED && !own && read.kind === "ready" && byline?.kind === "profile";

  const share = story !== undefined && forEveryone && (
    <ShareButton story={story.id} {...{ account, inProject }} onAsk={waits} />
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
      body = (
        <Text aria-live="polite">
          {intl.formatMessage({ id: inProject ? "projectPage.missing" : "stories.missing" })}
        </Text>
      );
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
            marks={story}
            authorPage={authorPage}
            {...(!answering && { onStep: go })}
            drive={{
              playing: !paused && !answering && !more.confirming,
              onPlaying: play,
              onEnd: () => {
                if (!answering) go(1);
              },
            }}
            store={images}
            wanted={focused}
            wordless={hidden}
            label={intl.formatMessage({ id: "stories.story" }, { name: isolate(authorName) })}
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
        backgroundColor: theme.colors.launch,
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
        <View style={{ gap: theme.space.sm }}>
          <StoryProgress index={index} pieces={shown.length} />
          <View
            style={{
              flexDirection: "row",
              flexWrap: "wrap",
              alignItems: "center",
              justifyContent: "flex-end",
              columnGap: theme.space.sm,
              minHeight: theme.touch.control,
            }}
          >
            <View
              ref={start}
              tabIndex={-1}
              testID="stories-start"
              style={{
                flexGrow: 1,
                flexShrink: 1,
                flexBasis: 3 * theme.touch.control,
                flexDirection: "row",
                alignItems: "center",
                gap: theme.space.sm,
              }}
            >
              {!inProject && name !== null && (
                <PageAvatar name={name} picture={authorLine?.picture} />
              )}
              <View style={{ flexShrink: 1, minWidth: 0 }}>
                <Text variant="label" role="heading" numberOfLines={1}>
                  {name ?? intl.formatMessage({ id: "stories.title" })}
                </Text>
                {story !== undefined && !over && (
                  <Text
                    variant="caption"
                    tone="muted"
                    testID="story-time"
                    spoken={intl.formatMessage(
                      { id: "stories.published" },
                      { ago: agoOf(api, story, intl) },
                    )}
                  >
                    {agoOf(api, story, intl)}
                  </Text>
                )}
              </View>
            </View>
            {offered && (
              <IconButton
                icon={stands ? "play" : "pause"}
                label={intl.formatMessage({ id: stands ? "stories.play" : "stories.pause" })}
                onPress={() => {
                  more.close();
                  play(stands);
                }}
              />
            )}
            {offered && (words !== null || !own || speaks) && (
              <IconButton
                ref={more.trigger}
                icon="more"
                label={intl.formatMessage({ id: "stories.more" })}
                expanded={more.confirming}
                onPress={more.confirming ? more.close : more.ask}
              />
            )}
            <IconButton
              ref={close}
              icon="close"
              label={intl.formatMessage({ id: "stories.close" })}
              onPress={leave}
            />
          </View>
          {offered && more.confirming && (
            <View
              testID="story-more"
              style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}
            >
              {words !== null && (
                <PillButton
                  label={intl.formatMessage({
                    id: hidden ? "stories.words.show" : "stories.words.hide",
                  })}
                  onPress={() => {
                    setWordless(hidden ? null : story.id);
                    more.cancel();
                  }}
                />
              )}
              {!own && speaks && (acts === "admin" || acts === "owner") && (
                <PillButton
                  {...linkTo(publishedByHref("story", story.id, author))}
                  label={intl.formatMessage({ id: "publishedBy.title" })}
                />
              )}
              {!own && (
                <ReportStory
                  id={story.id}
                  author={authorName}
                  mention={story.mentioned === api.account}
                  onAsk={waits}
                  onGone={more.close}
                />
              )}
              {/* The question is no wider than the screen. */}
              {takesOff && name !== null && (
                <View style={{ maxWidth: "100%" }}>
                  <AskedStep
                    key={`off-${story.id}`}
                    label={intl.formatMessage({ id: "stories.project.takeOff" })}
                    question={intl.formatMessage(
                      { id: "stories.project.takeOffConfirm" },
                      { name: isolate(authorName), project: isolate(name) },
                    )}
                    onAsk={waits}
                    onGo={() => takeOff(story.id)}
                  />
                </View>
              )}
            </View>
          )}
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
        {own && missed !== undefined && (
          <Notice
            testID="story-not-kept"
            size="caption"
            text={
              missed === "large"
                ? intl.formatMessage(
                    { id: "stories.notKeptLarge" },
                    { most: formatBytes(intl, BigInt(KEPT_VIDEO_MAX_BYTES)) },
                  )
                : intl.formatMessage({ id: "stories.notKept" })
            }
          />
        )}
        {sentGone && index === 0 && (
          <Notice
            testID="stories-sent-gone"
            size="caption"
            text={intl.formatMessage({ id: "stories.sentGone" })}
          />
        )}
        {body}
        {project !== null && name !== null && story !== undefined && !over && (
          <Text tone="muted" testID="story-author">
            {intl.formatMessage(
              { id: story.takenOff ? "stories.project.off" : "stories.project.by" },
              { name: isolate(authorName), project: isolate(name) },
            )}
          </Text>
        )}
        {answering && chosen !== null && name !== null && (
          <StoryAnswer
            api={api}
            account={author}
            name={isolate(authorName)}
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
        {(own || speaks) && offered && (
          <View style={{ gap: theme.space.sm }}>
            {own && forEveryone && (
              <OwnViews key={`views-${story.id}`} api={api} kind="stories" id={story.id} />
            )}
            <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
              {own && (
                <View style={{ maxWidth: "100%", justifyContent: "center" }}>
                  <KeepStep
                    key={`keep-${story.id}`}
                    api={api}
                    is={isHighlight}
                    video={story.content.kind === "video"}
                    words={words !== null}
                    mention={story.mentioned !== null}
                    onAsk={waits}
                    keep={() => keeper.keepLive(story)}
                  />
                </View>
              )}
              <View style={{ maxWidth: "100%" }}>
                <AskedStep
                  key={`delete-${story.id}`}
                  label={intl.formatMessage({ id: "stories.delete" })}
                  question={[
                    intl.formatMessage({ id: "stories.deleteConfirm" }),
                    ...(held ? [intl.formatMessage({ id: "stories.deleteKept" })] : []),
                    ...(isHighlight
                      ? [intl.formatMessage({ id: "highlights.staysAfterStory" })]
                      : []),
                  ].join(" ")}
                  onAsk={waits}
                  onGo={() => deleteStory(story.id)}
                />
              </View>
            </View>
          </View>
        )}
      </FieldScroll>
      {offered ? (
        <BottomBar testID="stories-actions">
          {/* Without a button of words the icons keep to the end. */}
          <View
            style={{
              flexGrow: 1,
              flexShrink: 1,
              flexBasis: own || speaks || canAnswer ? 2 * theme.touch.control : 0,
            }}
          >
            {(own || speaks || canAnswer) &&
              (canAnswer ? (
                <PillButton
                  ref={answer.trigger}
                  icon="message"
                  label={intl.formatMessage({ id: NAMED_LABELS.answerStory.label })}
                  name={intl.formatMessage(
                    { id: NAMED_LABELS.answerStory.name },
                    { name: isolate(authorName) },
                  )}
                  onPress={answer.ask}
                />
              ) : (
                <PillButton
                  {...linkTo(storyLikersHref(story.id, own ? undefined : author))}
                  icon="heart"
                  label={intl.formatMessage({
                    id: own ? "storyLikers.open" : "storyLikers.voiceTitle",
                  })}
                />
              ))}
          </View>
          {shown.length > 1 && (
            <>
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
            </>
          )}
          {likeable !== null && <LikeControl store={storyLikes} id={likeable} />}
          {/* Last, since what it says takes a line of its own after it. */}
          {share}
        </BottomBar>
      ) : (
        <View style={{ height: insets.bottom + theme.space.lg }} />
      )}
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
  onGone,
}: {
  id: string;
  author: string;
  /** Whether it mentions the reader, so that the form begins with words about that. */
  mention: boolean;
  onAsk: () => void;
  /** Hears that the form opens. */
  onGone: () => void;
}) {
  const intl = useIntl();
  const router = useRouter();
  const { confirming, ask, cancel, close, trigger } = useConfirmation(id);
  const label = intl.formatMessage({ id: NAMED_LABELS.reportStory.label });
  return confirming ? (
    // In the row beside other buttons the question would be as wide as its longest line.
    <View style={{ width: "100%" }}>
      <Confirm
        question={intl.formatMessage({ id: "report.storyConfirm" })}
        confirmLabel={label}
        cancelLabel={intl.formatMessage({ id: "common.cancel" })}
        onConfirm={() => {
          // Closed first, so a second press opens no second form.
          close();
          onGone();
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
