import { Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import { useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { useTabBarScroll } from "../navigation/useTabBarScroll";
import { useTabBarSpace } from "../navigation/useTabBarSpace";
import { BylineView, type TimelineByline } from "../page/Timeline";
import type { AccountApi, PublicProfile } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { checkHandle } from "../profile/rules";
import { handleOf } from "./resolvePage";
import { pageHref } from "./routes";
import { storesFor } from "../state/accountStores";

type Sort = "newest" | "handle";

type SearchResult = {
  readonly profiles: readonly PublicProfile[];
  readonly nextCursor: string | null;
  readonly rule: string;
};

type ListState =
  | { readonly kind: "idle" }
  | { readonly kind: "searching" }
  | {
      readonly kind: "done";
      readonly result: SearchResult;
      readonly moreLoading: boolean;
      readonly moreProblem: Problem | null;
    }
  | { readonly kind: "empty" }
  | { readonly kind: "error"; readonly problem: Problem };

/**
 * Searches for people by name or handle. The search runs when the person
 * presses Enter or the button, never per keystroke. The request is
 * unsigned: the hub does not learn who searched. A query that passes the
 * handle rules sets the sort to "handle" so the exact match comes first.
 */
export function SearchPeople({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const tabBar = useTabBarSpace();
  const scroll = useTabBarScroll();
  const { announcer } = storesFor(api);

  const [value, setValue] = useState("");
  const [fieldError, setFieldError] = useState<string | undefined>();
  const [sort, setSort] = useState<Sort>("newest");
  const [list, setList] = useState<ListState>({ kind: "idle" });
  const [activeQuery, setActiveQuery] = useState("");
  const genRef = useRef(0);
  const newStartRef = useRef<FocusTarget>(null);
  const newStartIndex = useRef(-1);

  const runSearch = async (query: string, sortOrder: Sort, cursor: string | null) => {
    const gen = ++genRef.current;
    if (cursor === null) {
      setList({ kind: "searching" });
      setActiveQuery(query);
    } else {
      setList((prev) =>
        prev.kind === "done"
          ? { ...prev, moreLoading: true, moreProblem: null }
          : prev,
      );
    }
    const answer = await api.searchProfiles(query, sortOrder, cursor);
    if (genRef.current !== gen) return;
    if (!answer.ok) {
      const { problem } = answer;
      if (
        cursor === null &&
        (problem.kind === "query_too_short" || problem.kind === "search_malformed")
      ) {
        setFieldError(intl.formatMessage(messageOf(problem)));
        setList({ kind: "idle" });
        return;
      }
      if (cursor !== null) {
        setList((prev) =>
          prev.kind === "done" ? { ...prev, moreLoading: false, moreProblem: problem } : prev,
        );
        return;
      }
      setList({ kind: "error", problem });
      return;
    }
    const page = answer.value;
    if (cursor === null) {
      if (page.profiles.length === 0) {
        setList({ kind: "empty" });
        announcer.say("search.emptyAnnounce");
      } else {
        setList({
          kind: "done",
          result: page,
          moreLoading: false,
          moreProblem: null,
        });
        announcer.say("search.resultsAnnounce");
      }
    } else {
      setList((prev) => {
        if (prev.kind !== "done") return prev;
        newStartIndex.current = prev.result.profiles.length;
        const merged: SearchResult = {
          profiles: [...prev.result.profiles, ...page.profiles],
          nextCursor: page.nextCursor,
          rule: page.rule,
        };
        return { kind: "done", result: merged, moreLoading: false, moreProblem: null };
      });
      focus(newStartRef.current);
    }
  };

  const submit = () => {
    setFieldError(undefined);
    const query = handleOf(value);
    if (query.length < 2) {
      setFieldError(intl.formatMessage({ id: "search.error.tooShort" }));
      return;
    }
    if (query.length > 100) {
      setFieldError(intl.formatMessage({ id: "search.error.malformed" }));
      return;
    }
    const sortOrder = checkHandle(query) === null ? "handle" : sort;
    if (sortOrder !== sort) setSort(sortOrder);
    void runSearch(query, sortOrder, null);
  };

  const switchSort = (next: Sort) => {
    setSort(next);
    if (activeQuery !== "") {
      void runSearch(activeQuery, next, null);
    }
  };

  const loadMore = () => {
    if (list.kind !== "done" || list.result.nextCursor === null || list.moreLoading) return;
    void runSearch(activeQuery, sort, list.result.nextCursor);
  };

  const retrySearch = () => {
    if (activeQuery !== "") void runSearch(activeQuery, sort, null);
  };

  const retryMore = () => {
    if (list.kind === "done" && list.result.nextCursor !== null) {
      void runSearch(activeQuery, sort, list.result.nextCursor);
    }
  };

  const profiles = list.kind === "done" ? list.result.profiles : [];
  const hasResults = profiles.length > 0;

  return (
    <ActionScreen
      testID="search-people"
      endSpace={tabBar}
      scroll={scroll}
      actions={
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "search.go" })}
          onPress={submit}
          disabled={list.kind === "searching"}
        />
      }
    >
      <Panel gap="lg">
        <Text variant="title" role="heading">
          {intl.formatMessage({ id: "search.title" })}
        </Text>
        <TextField
          testID="search-field"
          label={intl.formatMessage({ id: "search.label" })}
          hint={intl.formatMessage({ id: "search.hint" })}
          value={value}
          onChangeText={(text) => {
            setValue(text);
            setFieldError(undefined);
          }}
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          returnKeyType="search"
          onSubmitEditing={submit}
          {...(fieldError !== undefined && { error: fieldError })}
        />
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "search.privacy" })}
        </Text>
      </Panel>

      {list.kind === "searching" && (
        <Text tone="muted" aria-live="polite" testID="search-loading">
          {intl.formatMessage({ id: "timeline.loading" })}
        </Text>
      )}

      {list.kind === "error" && (
        <ProblemNotice
          problem={list.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: retrySearch,
          }}
          testID="search-error"
        />
      )}

      {list.kind === "empty" && (
        <Panel gap="sm" testID="search-empty">
          <Text>{intl.formatMessage({ id: "search.empty" })}</Text>
        </Panel>
      )}

      {hasResults && (
        <View style={{ gap: theme.space.md }} testID="search-results">
          <View
            style={{
              flexDirection: "row",
              gap: theme.space.sm,
              flexWrap: "wrap",
              alignItems: "center",
            }}
          >
            <PillButton
              variant={sort === "newest" ? "primary" : "outline"}
              label={intl.formatMessage({ id: "search.sortNewest" })}
              onPress={() => switchSort("newest")}
              disabled={sort === "newest" || list.kind !== "done"}
            />
            <PillButton
              variant={sort === "handle" ? "primary" : "outline"}
              label={intl.formatMessage({ id: "search.sortHandle" })}
              onPress={() => switchSort("handle")}
              disabled={sort === "handle" || list.kind !== "done"}
            />
          </View>

          {profiles.map((profile, index) => (
            <View
              key={profile.account}
              ref={index === newStartIndex.current ? newStartRef : undefined}
            >
              <Panel gap="sm">
                <BylineView byline={bylineOf(profile, intl, linkTo)} />
              </Panel>
            </View>
          ))}

          {list.kind === "done" && list.moreLoading && (
            <Text tone="muted">{intl.formatMessage({ id: "search.loadingMore" })}</Text>
          )}

          {list.kind === "done" && list.moreProblem !== null && (
            <ProblemNotice
              problem={list.moreProblem}
              action={{
                label: intl.formatMessage({ id: "common.tryAgain" }),
                onPress: retryMore,
              }}
            />
          )}

          {list.kind === "done" && !list.moreLoading && list.moreProblem === null && (
            list.result.nextCursor !== null ? (
              <PillButton
                label={intl.formatMessage({ id: "search.showMore" })}
                onPress={loadMore}
              />
            ) : (
              <Text tone="muted" testID="search-end">
                {intl.formatMessage({ id: "search.end" })}
              </Text>
            )
          )}
        </View>
      )}
    </ActionScreen>
  );
}

function bylineOf(
  profile: PublicProfile,
  intl: ReturnType<typeof useIntl>,
  linkTo: ReturnType<typeof useLinkTo>,
): TimelineByline {
  const name = profile.display_name.trim() || intl.formatMessage({ id: "feed.unnamed" });
  return {
    name,
    handle: intl.formatMessage({ id: "ownProfile.handle" }, { handle: profile.handle }),
    open: {
      label: intl.formatMessage(
        { id: "feed.openAuthor" },
        { name: isolate(name), handle: isolate(profile.handle) },
      ),
      ...linkTo(pageHref(profile.handle, profile.account)),
    },
  };
}
