import { Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import {
  memo,
  type ReactElement,
  type Ref,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import type { AccountApi, PublicProfile } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { bylineOf } from "./PeopleList";
import { pageHref } from "./routes";

type Sort = "newest" | "handle";

type SearchResult = {
  readonly profiles: readonly PublicProfile[];
  readonly nextCursor: string | null;
};

type ListState =
  | { readonly kind: "idle" }
  | { readonly kind: "searching" }
  | {
      readonly kind: "done";
      readonly result: SearchResult;
      readonly moreLoading: boolean;
      readonly moreProblem: Problem | null;
      /**
       * The row focus goes to after "Show more": the first new one, or the
       * last one when the page brought none. A new object each time.
       */
      readonly landing: { readonly account: string } | null;
    }
  | { readonly kind: "empty" }
  | { readonly kind: "error"; readonly problem: Problem };

/**
 * Searches for people by name or handle. The search runs when the person
 * presses Enter or the button, never per keystroke. The request is
 * unsigned: the hub does not learn who searched.
 *
 * When embedded in the Explore tab, `onActive` tells the parent whether
 * search results are showing, and `idle` renders under the form when the
 * search is at rest.
 */
export function SearchPeople({
  api,
  onActive,
  idle,
}: {
  api: AccountApi;
  onActive?: (active: boolean) => void;
  idle?: ReactElement;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { announcer } = storesFor(api);

  const [value, setValue] = useState("");
  const [fieldError, setFieldError] = useState<string | undefined>();
  const [sort, setSort] = useState<Sort>("newest");
  const [list, setList] = useState<ListState>({ kind: "idle" });
  const [activeQuery, setActiveQuery] = useState("");
  // The order was switched for this query: its buttons stay on screen while
  // the search runs again, or focus on the pressed one would fall to the page.
  const [resorted, setResorted] = useState(false);
  const focusRef = useRef<FocusTarget>(null);
  const abortRef = useRef<AbortController | null>(null);
  const genRef = useRef(0);

  const active = list.kind !== "idle";
  const activeRef = useRef(active);
  useLayoutEffect(() => {
    if (activeRef.current !== active) {
      activeRef.current = active;
      onActive?.(active);
    }
  }, [active, onActive]);

  // "Show more" left the screen while its page was read, so focus fell to
  // the page's start: it goes to the row the page names. Focus that the
  // person moved elsewhere meanwhile stays where they put it.
  const landing = list.kind === "done" ? list.landing : null;
  useEffect(() => {
    if (landing !== null) refocus(focusRef.current);
  }, [landing]);

  /** Ends the request in flight: an aborted read is no problem to show, and its answer is dropped. */
  const cancel = () => {
    abortRef.current?.abort();
    genRef.current += 1;
  };
  useEffect(
    () => () => {
      abortRef.current?.abort();
      genRef.current += 1;
    },
    [],
  );

  const runSearch = async (query: string, sortOrder: Sort, cursor: string | null) => {
    cancel();
    const controller = new AbortController();
    abortRef.current = controller;
    const gen = genRef.current;
    if (cursor === null) {
      setList({ kind: "searching" });
      setActiveQuery(query);
    } else {
      setList((prev) =>
        prev.kind === "done" ? { ...prev, moreLoading: true, moreProblem: null } : prev,
      );
    }
    const answer = await api.searchProfiles(query, sortOrder, cursor, controller.signal);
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
          landing: null,
        });
        announcer.say("search.resultsAnnounce");
      }
    } else {
      setList((prev) => {
        if (prev.kind !== "done") return prev;
        const existing = new Set(prev.result.profiles.map((p) => p.account));
        const fresh = page.profiles.filter((p) => !existing.has(p.account));
        const merged: SearchResult = {
          profiles: [...prev.result.profiles, ...fresh],
          nextCursor: page.nextCursor,
        };
        const account = (fresh[0] ?? prev.result.profiles.at(-1))?.account;
        return {
          kind: "done",
          result: merged,
          moreLoading: false,
          moreProblem: null,
          landing: account === undefined ? null : { account },
        };
      });
    }
  };

  const prepareQuery = (raw: string): string | null => {
    const stripped = raw.trim().replace(/^@/, "").trim();
    const normalized = stripped.normalize("NFC");
    const codePoints = [...normalized].length;
    if (codePoints < 2) {
      setFieldError(intl.formatMessage({ id: "search.error.tooShort" }));
      return null;
    }
    if (codePoints > 100) {
      setFieldError(intl.formatMessage({ id: "search.error.malformed" }));
      return null;
    }
    return normalized;
  };

  const submit = () => {
    setFieldError(undefined);
    const query = prepareQuery(value);
    if (query === null) {
      // Nothing is sent, and what was being read stops with it.
      cancel();
      setList((prev) =>
        prev.kind === "searching"
          ? { kind: "idle" }
          : prev.kind === "done"
            ? { ...prev, moreLoading: false }
            : prev,
      );
      return;
    }
    setResorted(false);
    void runSearch(query, sort, null);
  };

  const switchSort = (next: Sort) => {
    if (next === sort) return;
    setSort(next);
    setResorted(true);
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

  const profiles = list.kind === "done" ? list.result.profiles : [];
  const hasResults = profiles.length > 0;

  return (
    <View style={{ gap: theme.space.lg }}>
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
            if (text.trim() === "") {
              cancel();
              setList({ kind: "idle" });
              setActiveQuery("");
              setResorted(false);
            }
          }}
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          returnKeyType="search"
          onSubmitEditing={submit}
          {...(fieldError !== undefined && { error: fieldError })}
        />
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "search.go" })}
          onPress={submit}
          disabled={list.kind === "searching"}
        />
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "search.privacy" })}
        </Text>
      </Panel>

      {(hasResults || resorted) && (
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
            active={sort === "newest"}
            label={intl.formatMessage({ id: "search.sortNewest" })}
            onPress={() => switchSort("newest")}
          />
          <PillButton
            variant={sort === "handle" ? "primary" : "outline"}
            active={sort === "handle"}
            label={intl.formatMessage({ id: "search.sortHandle" })}
            onPress={() => switchSort("handle")}
          />
        </View>
      )}

      {list.kind === "searching" && (
        <Text tone="muted" aria-live="polite" testID="search-loading">
          {intl.formatMessage({ id: "search.loading" })}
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
          {profiles.map((profile) => (
            <ResultRow
              key={profile.account}
              ref={profile.account === landing?.account ? focusRef : undefined}
              profile={profile}
            />
          ))}

          {list.kind === "done" && list.moreLoading && (
            <Text tone="muted">{intl.formatMessage({ id: "search.loadingMore" })}</Text>
          )}

          {list.kind === "done" && list.moreProblem !== null && (
            <ProblemNotice
              problem={list.moreProblem}
              action={{
                label: intl.formatMessage({ id: "common.tryAgain" }),
                onPress: loadMore,
              }}
            />
          )}

          {list.kind === "done" &&
            !list.moreLoading &&
            list.moreProblem === null &&
            (list.result.nextCursor !== null ? (
              <PillButton
                label={intl.formatMessage({ id: "search.showMore" })}
                onPress={loadMore}
              />
            ) : (
              <Text tone="muted" testID="search-end">
                {intl.formatMessage({ id: "search.end" })}
              </Text>
            ))}
        </View>
      )}

      {!active && idle}
    </View>
  );
}

/** One result. It renders again only when its own props change, not with every key typed above it. */
const ResultRow = memo(function ResultRow({
  profile,
  ref,
}: {
  profile: PublicProfile;
  ref: Ref<FocusTarget> | undefined;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const byline = bylineOf({ kind: "profile", profile }, intl, (handle) =>
    linkTo(pageHref(handle, profile.account)),
  );
  return (
    <View ref={ref} tabIndex={-1}>
      <Panel gap="sm">
        <BylineView byline={byline} />
      </Panel>
    </View>
  );
});
