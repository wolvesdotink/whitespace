import {
  type AvatarSize,
  EmptyState,
  excerptOf,
  type IconName,
  type LinkTarget,
  linkPressable,
  Notice,
  Panel,
  PillButton,
  SurfaceProvider,
  TEXT_POST_LAYOUT,
  Text,
  TextCard,
  textPostLayout,
  through,
  useSurface,
  useTheme,
  webElement,
} from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import {
  createContext,
  memo,
  type ReactElement,
  type Ref,
  useCallback,
  useContext,
  useEffect,
  useId,
  useMemo,
  useRef,
  useState,
  useSyncExternalStore,
} from "react";
import {
  FlatList,
  Platform,
  Pressable,
  RefreshControl,
  useWindowDimensions,
  View,
  type ViewProps,
} from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { EntryBoundary, FailedEntry } from "../components/DrawingError";
import { type FocusTarget, refocus } from "../components/focus";
import { FieldScroll } from "../components/keyboard";
import { useAppShows } from "../components/useAppShows";
import type { When } from "../i18n/when";
import type { PostImage } from "../images/read";
import { useTabBarScroll } from "../navigation/useTabBarScroll";
import { useTabBarSpace } from "../navigation/useTabBarSpace";
import { PLAYS } from "../player/media";
import { RecordingPlayer } from "../player/RecordingPlayer";
import type { PostRecording } from "../player/read";
import type { ImageStore } from "../state/images";
import type { PagePicture } from "../state/pictures";
import { AdvertisingLabel } from "./AdvertisingLabel";
import { controlBeside, feedMove } from "./feedKeys";
import { useLatest } from "./LikeControl";
import { MarkLine } from "./MarkLine";
import { PageAvatar } from "./PageAvatar";
import { PostImages, usePhotoMaxHeight } from "./PostImages";
import { UnsupportedCard } from "./UnsupportedCard";

/** Who wrote a post, for a timeline that mixes authors, such as the feed. */
export type TimelineByline = {
  /** The display name, or a translated stand-in when there is none. */
  readonly name: string;
  readonly picture?: PagePicture;
  /** `@handle`, already formatted, if the author has one. */
  readonly handle?: string;
  /** Opens the author's page. Without it the line is plain text. */
  readonly open?: { readonly label: string } & LinkTarget;
};

/** One entry of a timeline, with its text already translated or verified. */
export type TimelineItem =
  | {
      readonly id: string;
      readonly kind: "text";
      readonly text: string;
      /** When the post was published. */
      readonly date: When;
      /** What marks the post as advertising, on one that its author signed or the hub marked as that. */
      readonly advertising?: string;
      /** The organisation that `advertising` names, whose page it leads to. */
      readonly payer?: string;
      /** That its author got a new key by email, which leads to the page of `byline`, or null. */
      readonly cameBack: string | null;
      readonly byline?: TimelineByline;
      /** The post's own controls, such as its menu, at the end of the line under it. */
      readonly menu?: ReactElement;
      /** A control under the post, such as the way to the posts it stands for. */
      readonly below?: ReactElement;
    }
  /**
   * A post of more than text: its blocks in order, where the images that
   * follow each other form one run.
   */
  | {
      readonly id: string;
      readonly kind: "post";
      readonly blocks: readonly TimelineBlock[];
      readonly date: When;
      readonly advertising?: string;
      /** The organisation that `advertising` names, whose page it leads to. */
      readonly payer?: string;
      /** That its author got a new key by email, which leads to the page of `byline`, or null. */
      readonly cameBack: string | null;
      readonly byline?: TimelineByline;
      readonly menu?: ReactElement;
      readonly below?: ReactElement;
    }
  /** A post the app cannot show, with a sentence that says why. */
  | { readonly id: string; readonly kind: "notice"; readonly text: string }
  /** An entry that is not a post, such as an account in a list, drawn by the caller. */
  | {
      readonly id: string;
      readonly kind: "row";
      readonly row: ReactElement;
      /** Whether it goes on the surface of the row before it, without a gap. */
      readonly joined?: boolean;
    };

/** One block of a post of more than text, as the timeline lays it out. */
export type TimelineBlock =
  | { readonly kind: "text"; readonly text: string }
  | { readonly kind: "images"; readonly images: readonly PostImage[] }
  | { readonly kind: "recording"; readonly recording: PostRecording }
  /** A part this version cannot show, with the sentence that says so. */
  | { readonly kind: "unsupported"; readonly text: string };

/** Where loading the list stands. */
export type TimelineStatus =
  | { readonly kind: "loading"; readonly label: string }
  | { readonly kind: "ready" }
  /** `retry` is left out where reading again cannot help, such as for a post that is gone. */
  | { readonly kind: "error"; readonly message: string; readonly retry?: Action };

/** Where loading the next page stands. */
export type TimelineMore =
  | { readonly kind: "end" }
  | { readonly kind: "idle"; readonly load: Action }
  | { readonly kind: "loading"; readonly label: string }
  /** `retry` is left out where reading again cannot help. */
  | { readonly kind: "error"; readonly message: string; readonly retry?: Action };

type Action = {
  readonly label: string;
  readonly onPress: () => void;
  /** Shown but not taking taps, such as the next page while a refresh runs. */
  readonly disabled?: boolean;
};

/** What a timeline without posts says, and what to do next. */
export type TimelineEmpty = {
  readonly icon?: IconName;
  readonly title: string;
  readonly body?: string;
  readonly action?: Action;
};

/** A sentence between two posts, or after the last one, that is no post itself. */
export type TimelineMark = {
  readonly text: string;
  /** The id of the post it stands before, or null after the last. */
  readonly before: string | null;
  /** Hears when the post beside it comes on screen: the one it stands before, or the last. */
  readonly onReached: () => void;
};

export type TimelineProps = {
  /** The page header, above the list. */
  header: ReactElement;
  /** The posts, in the order the hub gave them. The list does not sort. */
  items: readonly TimelineItem[];
  /** How the list is sorted, in words, such as "Newest first", or "" where the header says it. */
  rule: string;
  status: TimelineStatus;
  more: TimelineMore;
  /** An empty list shows none. */
  mark?: TimelineMark;
  /** What the list shows when the page has no posts. Without it, an empty list shows nothing. */
  empty?: TimelineEmpty;
  /**
   * Pull to refresh, if the list offers it. The header offers a button for
   * the same, for those who cannot pull.
   */
  refresh?: { refreshing: boolean; onRefresh: () => void };
  /** For screen readers. */
  label: string;
  readMore: string;
  showLess: string;
  /**
   * The start of the list, before its first row: where a screen moves
   * focus when the focused row leaves, as after a deletion.
   */
  startRef?: Ref<FocusTarget>;
  /**
   * Where the images of posts come from, and whether the screen is open.
   * Images are fetched only while the screen is open and their post is on
   * screen or next to it.
   */
  images?: { readonly store: ImageStore; readonly active: boolean };
  /**
   * Called with each post a person had in front of them: the screen is open,
   * the app shows, and for a second half of the post was visible, or it
   * covered half of the screen. The same post can come again.
   */
  onSeen?: (postId: string) => void;
  testID?: string;
};

/**
 * How many posts before the first one on screen, and after the last one,
 * count as near: their images are fetched, so a slow scroll finds them
 * there. One before covers a step back; two after cover the direction a
 * timeline is read in.
 */
const NEAR_BEFORE = 1;
const NEAR_AFTER = 2;

/**
 * The rows on screen, by index, and the id of the first, or none before the
 * list reported them. After the items change, the rows of before stay until
 * the list reports again: the id tells whether they are still these rows.
 */
type Window = {
  readonly first: number;
  readonly last: number;
  readonly id: string | undefined;
} | null;

/**
 * Which posts are near the screen, so their images may be fetched now. Each
 * post reads its own answer, so a scroll renders again only the posts whose
 * answer changed.
 */
class Nearness {
  #near: ReadonlySet<string> = new Set();
  readonly #listeners = new Set<() => void>();

  subscribe = (listener: () => void): (() => void) => {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  };

  has = (id: string): boolean => this.#near.has(id);

  set(near: ReadonlySet<string>): void {
    this.#near = near;
    for (const listener of this.#listeners) listener();
  }
}

const NearContext = createContext<Pick<Nearness, "subscribe" | "has">>(new Nearness());

/**
 * How much of a post's text names it, in graphemes: about one line, enough
 * to tell posts apart before a screen reader reads on into the post.
 */
const NAME_LENGTH = 80;

/**
 * An entry's name for screen readers: its author, that it is advertising, that
 * the author got a new key by email and the start of its text, or else what its video or recording is called, as
 * far as it shows them, and that a part of it cannot be shown.
 */
function nameOf(item: TimelineItem): string | undefined {
  switch (item.kind) {
    case "text":
      return named(item, item.text);
    case "post": {
      const played = item.blocks.find((block) => block.kind === "recording")?.recording;
      return named(
        item,
        item.blocks.find((block) => block.kind === "text")?.text ??
          (played?.title || played?.altText),
        item.blocks.find((block) => block.kind === "unsupported")?.text,
      );
    }
    case "notice":
      return item.text;
    case "row":
      return undefined;
  }
}

function named(
  { byline, advertising, cameBack }: Pick<HeaderItem, "byline" | "advertising" | "cameBack">,
  text: string | undefined,
  missing?: string,
): string | undefined {
  const start = text === undefined ? undefined : excerptOf(text, NAME_LENGTH);
  const parts = [byline?.name, advertising, cameBack, start, missing];
  const name = parts.filter((part) => part != null && part !== "").join(", ");
  return name === "" ? undefined : name;
}

type KeyEvent = Parameters<NonNullable<ViewProps["onKeyDown"]>>[0];

/** The ids of the posts within `NEAR_BEFORE` and `NEAR_AFTER` of the rows on screen. */
function nearIds(items: readonly TimelineItem[], window: Window): ReadonlySet<string> {
  if (window === null) return new Set();
  const first = Math.max(0, window.first - NEAR_BEFORE);
  return new Set(items.slice(first, window.last + NEAR_AFTER + 1).map((item) => item.id));
}

/**
 * One timeline of a page's posts, newest first, as a virtualised list on the
 * frame. It takes everything as props, so a person's page, an organisation's
 * and a project's can share it. It states its rule above the posts and never
 * sorts them. The next page comes only when the person asks for it, with the
 * button below the list or with Page Down on the last entry, so each page is a
 * place to stop ("It ends" in docs/PLAN.md).
 *
 * It remembers which long posts are open by item id, above the rows, so a
 * row the list recycles shows the right state. A post that leaves `items`
 * is forgotten and comes back closed.
 *
 * On the web the list is a feed of articles, one for each entry, after the
 * feed pattern of the WAI-ARIA Authoring Practices; see `feedKeys.ts` for
 * the keys. The feed element sits after the header and owns the articles,
 * because the list's own element holds the header and the footer too,
 * which a feed may not.
 */
export function Timeline({
  header,
  items,
  rule,
  status,
  more,
  mark,
  empty,
  refresh,
  label,
  readMore,
  showLess,
  startRef,
  images,
  onSeen,
  testID,
}: TimelineProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const tabBar = useTabBarSpace();
  const scroll = useTabBarScroll();
  const [expansion, setExpansion] = useState<Expansion>(() => ({ items, ids: new Set() }));
  let open = expansion.ids;
  if (expansion.items !== items) {
    // Setting state while rendering makes React render again at once,
    // before anything below renders, and with no effect.
    open = withinItems(open, items);
    setExpansion({ items, ids: open });
  }
  const toggle = useCallback((id: string) => {
    setExpansion((current) => {
      const ids = new Set(current.ids);
      if (!ids.delete(id)) ids.add(id);
      return { items: current.items, ids };
    });
  }, []);
  const [window, setWindow] = useState<Window>(null);
  // FlatList refuses a new function here after the first render.
  const onViewable = useRef(
    ({
      viewableItems,
    }: {
      viewableItems: readonly { index?: number | null | undefined; item?: TimelineItem }[];
    }) => {
      const indexes = viewableItems
        .map((token) => token.index)
        .filter((index): index is number => typeof index === "number");
      const [first, last] = [Math.min(...indexes), Math.max(...indexes)];
      const id = viewableItems.find((token) => token.index === first)?.item?.id;
      setWindow(indexes.length === 0 ? null : { first, last, id });
    },
  ).current;
  const active = images?.active === true;
  const [nearness] = useState(() => new Nearness());
  const near = useMemo(() => nearIds(items, active ? window : null), [items, active, window]);
  useEffect(() => nearness.set(near), [nearness, near]);
  const counting = useAppShows() && active;
  const looked = useRef<readonly (readonly TimelineItem[])[]>([[], []]);
  const tell = useLatest(() => {
    if (!counting || onSeen === undefined) return;
    // The list says nothing when it loses its last row, so what it named
    // before may be gone.
    const ids = new Set(looked.current.flat().map((item) => item.id));
    for (const item of items) {
      if (ids.has(item.id) && (item.kind === "text" || item.kind === "post")) onSeen(item.id);
    }
  });
  // What a covered screen or a hidden tab drew counts a second after it shows.
  useEffect(() => {
    if (!counting) return;
    const shown = setTimeout(() => tell.current(), SEEN_AFTER_MS);
    return () => clearTimeout(shown);
  }, [counting, tell]);
  const [viewability] = useState(() => [
    { viewabilityConfig: VIEWABILITY, onViewableItemsChanged: onViewable },
    ...SEEN.map((viewabilityConfig, rule) => ({
      viewabilityConfig,
      onViewableItemsChanged: ({ viewableItems }: { viewableItems: { item: TimelineItem }[] }) => {
        looked.current = looked.current.map((items, at) =>
          at === rule ? viewableItems.map(({ item }) => item) : items,
        );
        tell.current();
      },
    })),
  ]);
  // The post beside the mark, by index, or -1 without a mark.
  const beside =
    mark === undefined
      ? -1
      : mark.before === null
        ? items.length - 1
        : items.findIndex((item) => item.id === mark.before);
  const reached =
    window !== null &&
    items[window.first]?.id === window.id &&
    beside >= window.first &&
    beside <= window.last;
  const onReached = mark?.onReached;
  useEffect(() => {
    if (reached) onReached?.();
  }, [reached, onReached]);
  const web = Platform.OS === "web";
  const feedId = useId();
  const markId = `${feedId}mark`;
  const markText = mark !== undefined && (
    <View id={markId} testID="timeline-mark" style={{ paddingVertical: theme.space.md }}>
      <Text variant="label" align="center">
        {mark.text}
      </Text>
    </View>
  );
  const entryId = (index: number) => `${feedId}-${index}`;
  // Who asked for the next page waits for it here, and the entry at `index`
  // takes focus when it mounts. After Page Down only if focus is still in
  // `from`. The button leaves the screen while the page is read, so without
  // `from` only if focus is nowhere.
  const awaited = useRef<{ readonly index: number; readonly from?: HTMLElement } | null>(null);
  const onEntryKey = (index: number) => (event: KeyEvent) => {
    const move = feedMove(event);
    const entry = webElement(event.currentTarget);
    if (move === null || entry === null) return;
    // The key is taken from the browser only where it moves focus or
    // starts the wait for the next page. Otherwise it scrolls as usual.
    if (move === "previous" || move === "next") {
      const to = document.getElementById(entryId(move === "next" ? index + 1 : index - 1));
      if (to !== null) {
        event.preventDefault();
        to.focus();
      } else if (move === "next" && index === items.length - 1) {
        const loads = more.kind === "idle" && more.load.disabled !== true;
        if (loads || more.kind === "loading") {
          event.preventDefault();
          awaited.current = { index: index + 1, from: entry };
        }
        if (loads) more.load.onPress();
      }
      return;
    }
    const entries = Array.from(document.querySelectorAll<HTMLElement>(`[id^="${feedId}-"]`));
    const [first, last] = [entries.at(0), entries.at(-1)];
    if (first === undefined || last === undefined) return;
    const control = controlBeside(first, last, move);
    if (control === null) return;
    event.preventDefault();
    control.focus();
  };
  const arrived = (index: number) => (node: FocusTarget | null) => {
    const waiting = awaited.current;
    const element = webElement(node);
    if (waiting === null || waiting.index !== index || element === null) return;
    awaited.current = null;
    if (waiting.from === undefined) refocus(node);
    else if (waiting.from.contains(document.activeElement)) element.focus();
  };
  const side = Math.max(insets.left, insets.right) + theme.layout.gutter;
  const inset = (child: ReactElement, joined = false) => (
    <View
      style={{
        // The list puts a gap between all of its rows.
        ...(joined && { marginTop: -theme.space.sm }),
        paddingHorizontal: side,
        width: "100%",
        maxWidth: theme.layout.maxContentWidth + 2 * side,
        alignSelf: "center",
      }}
    >
      {child}
    </View>
  );

  const listHeader = inset(
    <View style={{ gap: theme.space.lg, paddingBottom: theme.space.sm }}>
      {header}
      <View
        ref={startRef}
        tabIndex={-1}
        testID="timeline-start"
        // Without a rule it takes no room.
        style={rule === "" && { marginTop: -theme.space.lg }}
      >
        {rule !== "" && (
          <Text variant="caption" tone="muted">
            {rule}
          </Text>
        )}
      </View>
      {/* A refresh that failed keeps the posts on screen and says why above them. */}
      {status.kind === "error" && items.length > 0 && (
        <Notice
          text={status.message}
          {...(status.retry !== undefined && { action: status.retry })}
        />
      )}
      {web && items.length > 0 && (
        <View
          role="feed"
          aria-label={label}
          aria-busy={more.kind === "loading"}
          aria-owns={items.map((_, index) => entryId(index)).join(" ")}
          style={{ position: "absolute" }}
        />
      )}
    </View>,
  );

  const emptyContent =
    status.kind === "loading" ? (
      <Panel>
        <Text tone="muted" aria-live="polite">
          {status.label}
        </Text>
      </Panel>
    ) : status.kind === "error" ? (
      <Panel>
        <Notice
          text={status.message}
          {...(status.retry !== undefined && { action: status.retry })}
        />
      </Panel>
    ) : empty !== undefined ? (
      <Panel>
        <EmptyState
          icon={empty.icon ?? "create"}
          title={empty.title}
          {...(empty.body !== undefined && { body: empty.body })}
          {...(empty.action !== undefined && { action: empty.action })}
        />
      </Panel>
    ) : null;

  const askFor = (next: Action) => {
    awaited.current = { index: items.length };
    next.onPress();
  };
  const retry = more.kind === "error" ? more.retry : undefined;
  const footer =
    items.length === 0 ? null : more.kind === "end" ? (
      mark?.before === null && markText ? (
        markText
      ) : null
    ) : more.kind === "idle" ? (
      <View style={{ alignItems: "center", paddingTop: theme.space.sm }}>
        <PillButton {...more.load} onPress={() => askFor(more.load)} />
      </View>
    ) : more.kind === "loading" ? (
      <Text tone="muted" align="center" aria-live="polite">
        {more.label}
      </Text>
    ) : (
      <Notice
        text={more.message}
        {...(retry !== undefined && { action: { ...retry, onPress: () => askFor(retry) } })}
      />
    );

  return (
    <NearContext value={nearness}>
      <FlatList
        {...scroll}
        testID={testID}
        aria-label={label}
        style={{ flex: 1, backgroundColor: theme.colors.frame }}
        // The header can hold a field, such as the one for a comment.
        renderScrollComponent={(props) => <FieldScroll {...props} />}
        data={items}
        keyExtractor={(item) => item.id}
        extraData={open}
        renderItem={({ item, index }) => {
          const joined = item.kind === "row" && item.joined === true;
          const entry = (failed: boolean) => {
            const shown = failed ? (
              <FailedEntry />
            ) : (
              <>
                <TimelineEntry
                  item={item}
                  open={open}
                  toggle={toggle}
                  readMore={readMore}
                  showLess={showLess}
                  images={images?.store}
                />
                {"below" in item && (
                  <View style={{ alignItems: "center", paddingTop: theme.space.sm }}>
                    {item.below}
                  </View>
                )}
              </>
            );
            if (!web) return shown;
            // The name quotes the entry, so one that failed has none.
            const name = failed ? undefined : nameOf(item);
            return (
              <View
                ref={arrived(index)}
                id={entryId(index)}
                role="article"
                tabIndex={-1}
                {...(name !== undefined && { "aria-label": name })}
                aria-posinset={index + 1}
                aria-setsize={more.kind === "end" ? items.length : -1}
                // The keys of the feed move from post to post, past the mark.
                {...(index === beside && { "aria-describedby": markId })}
                onKeyDown={onEntryKey(index)}
                style={{ borderRadius: joined ? 0 : theme.radius.panel }}
              >
                {shown}
              </View>
            );
          };
          return inset(
            <>
              {mark?.before === item.id && markText}
              <EntryBoundary>{entry}</EntryBoundary>
            </>,
            joined,
          );
        }}
        viewabilityConfigCallbackPairs={viewability}
        ListHeaderComponent={listHeader}
        ListEmptyComponent={emptyContent === null ? undefined : inset(emptyContent)}
        ListFooterComponent={footer === null ? undefined : inset(footer)}
        refreshControl={
          refresh === undefined ? undefined : (
            <RefreshControl
              refreshing={refresh.refreshing}
              onRefresh={refresh.onRefresh}
              tintColor={theme.colors.onFrame}
              colors={[theme.colors.onPanel]}
              progressBackgroundColor={theme.colors.panel}
            />
          )
        }
        contentContainerStyle={{
          flexGrow: 1,
          gap: theme.space.sm,
          paddingTop: insets.top + theme.space.lg,
          paddingBottom: tabBar + theme.layout.gutter,
        }}
      />
    </NearContext>
  );
}

/** A row counts as on screen once any of it shows. */
const VIEWABILITY = { itemVisiblePercentThreshold: 1 };

/** How long a post is on screen before it counts as seen. */
const SEEN_AFTER_MS = 1000;

/** When a post counts as seen: half of it shows, or, for one taller than the screen, it covers half of that. */
const SEEN = [
  { itemVisiblePercentThreshold: 50, minimumViewTime: SEEN_AFTER_MS },
  { viewAreaCoveragePercentThreshold: 50, minimumViewTime: SEEN_AFTER_MS },
];

/** One row. It renders again only when its own props change, not on every scroll. */
const TimelineEntry = memo(function TimelineEntry({
  item,
  open,
  toggle,
  readMore,
  showLess,
  images,
}: {
  item: TimelineItem;
  open: ReadonlySet<string>;
  toggle: (id: string) => void;
  readMore: string;
  showLess: string;
  images: ImageStore | undefined;
}) {
  if (item.kind === "row") return item.row;
  if (item.kind === "post") return <PostEntry item={item} images={images} />;
  if (item.kind === "notice") {
    return (
      <Panel>
        <Text tone="muted">{item.text}</Text>
      </Panel>
    );
  }
  const expanded = open.has(item.id);
  const truncated =
    textPostLayout(item.text) === "article" &&
    excerptOf(item.text, TEXT_POST_LAYOUT.excerptLength) !== item.text.trim();
  return (
    <TextCard
      text={item.text}
      header={hasHeader(item) && <PostHeader item={item} />}
      footer={<PostFooter item={item} />}
      {...(truncated && {
        readMore: {
          label: expanded ? showLess : readMore,
          onPress: () => toggle(item.id),
          expanded,
        },
      })}
    />
  );
});

/** One post outside a list, whole, with its images fetched while its screen is in view. */
export function SinglePost({
  item,
  images,
}: {
  item: Extract<TimelineItem, { kind: "text" | "post" }>;
  images: ImageStore;
}) {
  // As blocks, since the card of a long text shows only its start.
  const blocks = item.kind === "post" ? item.blocks : [{ kind: "text" as const, text: item.text }];
  // A post on its own has the room to say when, and not only how long ago.
  const whole = { text: item.date.spoken, spoken: item.date.spoken };
  const focused = useIsFocused();
  const near = useMemo(() => ({ subscribe: () => () => {}, has: () => focused }), [focused]);
  return (
    <NearContext value={near}>
      <PostEntry item={{ ...item, kind: "post", blocks, date: whole }} images={images} />
    </NearContext>
  );
}

type HeaderItem = Pick<
  Extract<TimelineItem, { kind: "text" }>,
  "byline" | "advertising" | "payer" | "cameBack" | "date" | "menu"
>;

/** Whether a reader has to know something of the author or the post before its content. */
const isMarked = (item: HeaderItem) => item.advertising !== undefined || item.cameBack !== null;

const hasHeader = (item: HeaderItem) => item.byline !== undefined || isMarked(item);

/** The author, and what a reader has to know of them and of the post, above its content. */
function PostHeader({ item }: { item: HeaderItem }) {
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.sm }}>
      {item.byline !== undefined && <BylineView byline={item.byline} />}
      {isMarked(item) && (
        <View>
          {item.advertising !== undefined && (
            <AdvertisingLabel text={item.advertising} payer={item.payer} testID="advertising" />
          )}
          {item.cameBack !== null && (
            <MarkLine text={item.cameBack} page={item.byline?.open} testID="came-back" />
          )}
        </View>
      )}
    </View>
  );
}

/** The date and the post's own controls, under its content, so that the content comes first. */
function PostFooter({ item }: { item: HeaderItem }) {
  const theme = useTheme();
  return (
    <View
      style={{
        flexDirection: "row",
        alignItems: "center",
        flexWrap: "wrap",
        gap: theme.space.xs,
        minHeight: theme.touch.min,
        // The glyph of the last control lines up with the text above it.
        marginEnd: item.menu === undefined ? 0 : -theme.space.sm,
      }}
    >
      {/* A long date breaks before it pushes a control to the next line. */}
      <View style={{ flexGrow: 1, flexShrink: 1, flexBasis: LEAST_DATE, minWidth: 0 }}>
        <Text variant="caption" tone="muted" testID="post-date" spoken={item.date.spoken}>
          {item.date.text}
        </Text>
      </View>
      {item.menu}
    </View>
  );
}

/** The room a date takes at least beside the controls, in points. */
const LEAST_DATE = 88;

/** How wide the picture of a block is for its height, or `undefined` for a block without one. */
function pictureRatio(block: TimelineBlock): number | undefined {
  if (block.kind === "images") return block.images[0]?.ratio;
  if (block.kind !== "recording") return undefined;
  const { medium, removed, ratio } = block.recording;
  return PLAYS && medium === "video" && !removed ? ratio : undefined;
}

/** The least width and height of a photo that has room for its author's name, in points. */
const OVERLAY_MIN = { width: 280, height: 260 } as const;
/** With text larger than this, the name would cover too much of the photo. */
const OVERLAY_MAX_FONT_SCALE = 1.3;

/**
 * Where the author's name lies on the photo or the video that opens a post, from the edges
 * of the post's images, or null where it stands above it: a mark must never
 * lie over a picture, and a small photo or large text has no room for a name.
 */
function useOverlay(item: Extract<TimelineItem, { kind: "post" }>, gone: boolean): number | null {
  const theme = useTheme();
  const window = useWindowDimensions();
  const insets = useSafeAreaInsets();
  const maxHeight = usePhotoMaxHeight();
  const [lead] = item.blocks;
  if (lead === undefined || item.byline === undefined || isMarked(item)) return null;
  const ratio = gone ? undefined : pictureRatio(lead);
  if (ratio === undefined || window.fontScale > OVERLAY_MAX_FONT_SCALE) return null;
  const side = Math.max(insets.left, insets.right) + theme.layout.gutter;
  const room = Math.min(window.width - 2 * side, theme.layout.maxContentWidth) - 2 * theme.space.sm;
  const width = Math.min(room, maxHeight * ratio);
  if (width < OVERLAY_MIN.width || width / ratio < OVERLAY_MIN.height) return null;
  return (room - width) / 2 + theme.space.sm;
}

/**
 * A post of more than text, on one panel: the header and the text set in
 * from the panel's edge as on a text post, the images and the cards of
 * parts this version cannot show inset by `space.sm` with corners that run
 * parallel to the panel's. Its text is shown whole, in body type.
 *
 * A post that opens with a photo or a video opens with the picture itself, and its author
 * stands on it (`useOverlay`).
 */
function PostEntry({
  item,
  images,
}: {
  item: Extract<TimelineItem, { kind: "post" }>;
  images: ImageStore | undefined;
}) {
  const theme = useTheme();
  const nearness = useContext(NearContext);
  const isNear = () => nearness.has(item.id);
  const near = useSyncExternalStore(nearness.subscribe, isNear, isNear);
  const inner = theme.space.xl - theme.space.sm;
  // A video can turn out to be taken down only once it is played.
  const [gone, setGone] = useState(false);
  const overlay = useOverlay(item, gone);
  const onPhoto = images !== undefined && overlay !== null && item.byline !== undefined;
  return (
    <Panel padding="sm" gap="md">
      {onPhoto ? (
        <View
          style={[
            {
              position: "absolute",
              zIndex: 1,
              top: 2 * theme.space.sm,
              start: theme.space.sm + overlay,
              end: theme.space.sm + overlay,
              alignItems: "flex-start",
            },
            through,
          ]}
        >
          <View
            testID="byline-on-photo"
            style={{
              maxWidth: "100%",
              paddingStart: theme.space.xs,
              paddingEnd: theme.space.md,
              borderRadius: theme.radius.pill,
              backgroundColor: theme.colors.glassTint,
            }}
          >
            <SurfaceProvider surface="ink">
              <BylineView byline={item.byline} onPhoto />
            </SurfaceProvider>
          </View>
        </View>
      ) : (
        hasHeader(item) && (
          <View style={{ paddingHorizontal: inner, paddingTop: inner }}>
            <PostHeader item={item} />
          </View>
        )
      )}
      {item.blocks.map((block, index) => {
        const key = `${item.id}-${index}`;
        if (block.kind === "text") {
          return (
            <View key={key} style={{ paddingHorizontal: inner }}>
              <Text variant="body">{block.text}</Text>
            </View>
          );
        }
        if (block.kind === "unsupported") return <UnsupportedCard key={key} text={block.text} />;
        if (images === undefined) return null;
        if (block.kind === "recording") {
          return (
            <RecordingPlayer
              key={key}
              recording={block.recording}
              onRemoved={() => setGone(true)}
              store={images}
              near={near}
              testID={`recording-${item.id}-${index}`}
            />
          );
        }
        return (
          <PostImages
            key={key}
            store={images}
            images={block.images}
            near={near}
            testID={`images-${item.id}-${index}`}
          />
        );
      })}
      <View style={{ paddingHorizontal: inner }}>
        <PostFooter item={item} />
      </View>
    </Panel>
  );
}

/**
 * The author of a post: the picture, the name and the handle, each its own
 * line so a right-to-left name keeps its direction. The name and the handle
 * are a link to the author's page when there is one, with a target of at
 * least 44 pt. The picture sits beside the link, not in it: the initials in
 * its place are drawn text that screen readers skip, and inside the link they would be part of
 * its visible label but not of its name (WCAG 2.5.3, label in name).
 *
 * A tap on the picture opens the page too, since a person aims there first.
 * That press is for the finger only: hidden from assistive technology, out
 * of the Tab order on the web, and no accessibility element on iOS, so the
 * link stays the one control a screen reader or the keyboard finds.
 */
export function BylineView({
  byline,
  onPhoto = false,
  whole = true,
  pictured = true,
  size = "small",
}: {
  byline: TimelineByline;
  /** Whether a long name wraps, and not ends in an ellipsis where a line is all there is. */
  whole?: boolean;
  /** Whether the picture shows. Without it, the names have its room. */
  pictured?: boolean;
  size?: AvatarSize;
  /** Keeps each line whole on one, and as light as the other, where it lies on a photo. */
  onPhoto?: boolean;
}) {
  const theme = useTheme();
  const surface = useSurface();
  const oneLine = (onPhoto || !whole) && { numberOfLines: 1 };
  const names = (
    <View style={{ flexShrink: 1, minWidth: 0 }}>
      <Text variant="label" {...oneLine}>
        {byline.name}
      </Text>
      {byline.handle !== undefined && (
        <Text variant="caption" {...oneLine} {...(!onPhoto && { tone: "muted" })}>
          {byline.handle}
        </Text>
      )}
    </View>
  );
  return (
    <View
      testID="byline"
      style={{
        flexDirection: "row",
        alignItems: "center",
        gap: theme.space.sm,
        minHeight: theme.touch.min,
        // In a row that wraps, a long name would else make it wider than the screen.
        maxWidth: "100%",
      }}
    >
      {!pictured ? null : byline.open === undefined ? (
        <PageAvatar name={byline.name} picture={byline.picture} size={size} />
      ) : (
        <Pressable
          testID="byline-avatar"
          onPress={byline.open.onPress}
          accessible={false}
          aria-hidden
          focusable={false}
          tabIndex={-1}
        >
          <PageAvatar name={byline.name} picture={byline.picture} size={size} />
        </Pressable>
      )}
      {byline.open === undefined ? (
        names
      ) : (
        <Pressable
          {...linkPressable(byline.open)}
          aria-label={byline.open.label}
          style={({ pressed }) => ({
            flexShrink: 1,
            minWidth: 0,
            minHeight: theme.touch.min,
            justifyContent: "center",
            paddingHorizontal: theme.space.xs,
            borderRadius: theme.radius.pill,
            backgroundColor: pressed ? surface.pressed : undefined,
          })}
        >
          {names}
        </Pressable>
      )}
    </View>
  );
}

type Expansion = { items: readonly TimelineItem[]; ids: ReadonlySet<string> };

/** The ids that are still in `items`. Returns `ids` itself when all are. */
function withinItems(
  ids: ReadonlySet<string>,
  items: readonly TimelineItem[],
): ReadonlySet<string> {
  if (ids.size === 0) return ids;
  const present = new Set(items.map((item) => item.id));
  const kept = [...ids].filter((id) => present.has(id));
  return kept.length === ids.size ? ids : new Set(kept);
}
