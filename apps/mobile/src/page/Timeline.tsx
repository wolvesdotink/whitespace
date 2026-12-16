import {
  EmptyState,
  excerptOf,
  Notice,
  Panel,
  PillButton,
  TEXT_POST_LAYOUT,
  Text,
  TextCard,
  textPostLayout,
  useTheme,
} from "@whitespace/ui";
import { type ReactElement, useCallback, useState } from "react";
import { FlatList, RefreshControl, View } from "react-native";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import { useTabBarScroll } from "../navigation/useTabBarScroll";
import { useTabBarSpace } from "../navigation/useTabBarSpace";

/** One entry of a timeline, with its text already translated or verified. */
export type TimelineItem =
  | {
      readonly id: string;
      readonly kind: "text";
      readonly text: string;
      /** When the post was published, already formatted. */
      readonly date: string;
    }
  /** A post the app cannot show, with a sentence that says why. */
  | { readonly id: string; readonly kind: "notice"; readonly text: string };

/** Where loading the list stands. */
export type TimelineStatus =
  | { readonly kind: "loading"; readonly label: string }
  | { readonly kind: "ready" }
  | { readonly kind: "error"; readonly message: string; readonly retry: Action };

/** Where loading the next page stands. */
export type TimelineMore =
  | { readonly kind: "end" }
  | { readonly kind: "idle"; readonly load: Action }
  | { readonly kind: "loading"; readonly label: string }
  | { readonly kind: "error"; readonly message: string; readonly retry: Action };

type Action = { readonly label: string; readonly onPress: () => void };

export type TimelineProps = {
  /** The page header, above the list. */
  header: ReactElement;
  /** The posts, in the order the hub gave them. The list does not sort. */
  items: readonly TimelineItem[];
  /** How the list is sorted, in words, such as "Newest first". */
  rule: string;
  status: TimelineStatus;
  more: TimelineMore;
  /** What the list shows when the page has no posts. */
  empty: { title: string; body: string };
  /** Pull to refresh. The header offers a button for the same, for those who cannot pull. */
  refresh: { refreshing: boolean; onRefresh: () => void };
  /** For screen readers. */
  label: string;
  readMore: string;
  showLess: string;
  testID?: string;
};

/**
 * One timeline of a page's posts, newest first, as a virtualised list on the
 * frame. It takes everything as props, so a person's page, an organisation's
 * and a project's can share it. It states its rule above the posts, never
 * sorts them, and loads the next page near the end of the list, with a
 * button for the same.
 */
export function Timeline({
  header,
  items,
  rule,
  status,
  more,
  empty,
  refresh,
  label,
  readMore,
  showLess,
  testID,
}: TimelineProps) {
  const theme = useTheme();
  const insets = useSafeAreaInsets();
  const tabBar = useTabBarSpace();
  const scroll = useTabBarScroll();
  const [open, setOpen] = useState<ReadonlySet<string>>(() => new Set());
  const toggle = useCallback((id: string) => {
    setOpen((current) => {
      const next = new Set(current);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  }, []);
  const side = Math.max(insets.left, insets.right) + theme.layout.gutter;
  const inset = (child: ReactElement) => (
    <View
      style={{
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
      <Text variant="caption" tone="muted">
        {rule}
      </Text>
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
        <Notice text={status.message} action={status.retry} />
      </Panel>
    ) : (
      <Panel>
        <EmptyState icon="create" title={empty.title} body={empty.body} />
      </Panel>
    );

  const footer =
    items.length === 0 || more.kind === "end" ? null : more.kind === "idle" ? (
      <View style={{ alignItems: "center", paddingTop: theme.space.sm }}>
        <PillButton {...more.load} />
      </View>
    ) : more.kind === "loading" ? (
      <Text tone="muted" align="center" aria-live="polite">
        {more.label}
      </Text>
    ) : (
      <Notice text={more.message} action={more.retry} />
    );

  return (
    <FlatList
      {...scroll}
      testID={testID}
      aria-label={label}
      style={{ flex: 1, backgroundColor: theme.colors.frame }}
      contentInsetAdjustmentBehavior="never"
      data={items}
      keyExtractor={(item) => item.id}
      extraData={open}
      renderItem={({ item }) =>
        inset(
          <TimelineEntry
            item={item}
            open={open}
            toggle={toggle}
            readMore={readMore}
            showLess={showLess}
          />,
        )
      }
      ListHeaderComponent={listHeader}
      ListEmptyComponent={inset(emptyContent)}
      ListFooterComponent={footer === null ? undefined : inset(footer)}
      onEndReachedThreshold={0.5}
      onEndReached={() => {
        if (more.kind === "idle") more.load.onPress();
      }}
      refreshControl={
        <RefreshControl
          refreshing={refresh.refreshing}
          onRefresh={refresh.onRefresh}
          tintColor={theme.colors.onFrame}
          colors={[theme.colors.onPanel]}
          progressBackgroundColor={theme.colors.panel}
        />
      }
      contentContainerStyle={{
        flexGrow: 1,
        gap: theme.space.sm,
        paddingTop: insets.top + theme.space.lg,
        paddingBottom: tabBar + theme.layout.gutter,
      }}
    />
  );
}

function TimelineEntry({
  item,
  open,
  toggle,
  readMore,
  showLess,
}: {
  item: TimelineItem;
  open: ReadonlySet<string>;
  toggle: (id: string) => void;
  readMore: string;
  showLess: string;
}) {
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
      header={
        <Text variant="caption" tone="muted">
          {item.date}
        </Text>
      }
      {...(truncated && {
        readMore: {
          label: expanded ? showLess : readMore,
          onPress: () => toggle(item.id),
          expanded,
        },
      })}
    />
  );
}
