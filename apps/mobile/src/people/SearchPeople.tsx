import type { MessageId } from "@whitespace/i18n";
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
import { Keyboard, View } from "react-native";
import type { FocusTarget } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import { FoundOrganisations } from "../organisations/FoundOrganisations";
import { BylineView } from "../page/Timeline";
import { useShowMore } from "../page/useShowMore";
import type { AccountApi, PublicProfile } from "../session/controller";
import { messageOf, refusesText } from "../session/problems";
import { storesFor, useLeaveOut, useSnapshot } from "../state/accountStores";
import { PagedList, type PageReader } from "../state/pagedList";
import { bylineOf } from "./PeopleList";
import { pageHref } from "./routes";

/** The orders a person can choose, each with its button's label. */
const SORTS = [
  ["newest", "search.sortNewest"],
  ["handle", "search.sortHandle"],
] as const;
type Sort = (typeof SORTS)[number][0];

type Found = { readonly id: string; readonly profile: PublicProfile };

const accountOf = (found: Found) => found.id;

type Search = {
  readonly query: string;
  /** Counts the presses of the button: each one also asks for organisations again. */
  readonly asked: number;
  readonly list: PagedList<Found>;
  /**
   * It runs the shown query in another order. The buttons for the order
   * then stay on screen while it reads, or focus on the pressed one would
   * fall to the page.
   */
  readonly resorted: boolean;
};

/** What the screen reads while there is no search: a list nothing loads. */
const NO_RESULTS = new PagedList<Found>(() => Promise.reject(new Error("no search runs")));

/**
 * Searches for people by name or handle, and under them for organisations by
 * name. The search runs when the person presses Enter or the button, never per
 * keystroke. The request is unsigned: the hub does not learn who searched. A
 * search that another one replaces is aborted, and nothing shows its list any more.
 *
 * `onActive` tells the parent whether a search shows, and `idle` renders
 * under the form while none does.
 */
export function SearchPeople({
  api,
  onActive,
  idle,
}: {
  api: AccountApi;
  onActive: (active: boolean) => void;
  idle: ReactElement;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { announcer, blockStore } = storesFor(api);

  const [value, setValue] = useState("");
  const [fieldError, setFieldError] = useState<MessageId | null>(null);
  const [sort, setSort] = useState<Sort>("newest");
  const [search, setSearch] = useState<Search | null>(null);
  const running = useRef<AbortController | null>(null);
  useEffect(() => () => running.current?.abort(), []);

  const list = search?.list ?? NO_RESULTS;
  useLeaveOut(blockStore, list, accountOf);
  const { first, items, more } = useSnapshot(list);
  const { showMore, rowRef } = useShowMore(list);
  const problem = first.kind === "error" ? first.problem : null;
  // What the hub refuses about the query shows at the field, as the app's own check does.
  const refused = problem !== null && refusesText(problem);
  const error = refused ? messageOf(problem).id : fieldError;

  const active = search !== null && !refused;
  useLayoutEffect(() => onActive(active), [active, onActive]);

  const stop = () => {
    running.current?.abort();
    setSearch(null);
  };

  const run = (query: string, asked: number, order: Sort, resorted: boolean) => {
    running.current?.abort();
    const abort = new AbortController();
    running.current = abort;
    const read: PageReader<Found> = async (cursor) => {
      const answer = await api.searchProfiles(query, order, cursor, abort.signal);
      if (!answer.ok) return answer;
      const { profiles, nextCursor } = answer.value;
      const people = profiles.map((profile) => ({ id: profile.account, profile }));
      return { ok: true, value: { items: people, nextCursor } };
    };
    const found = new PagedList(blockStore.leaveOut(accountOf, read));
    setSearch({ query, asked, list: found, resorted });
    void found.load().then(() => {
      const answer = found.getSnapshot();
      if (abort.signal.aborted || answer.first.kind !== "ready") return;
      announcer.say(answer.items.length === 0 ? "search.emptyAnnounce" : "search.resultsAnnounce");
    });
  };

  const submit = () => {
    const query = value.trim().replace(/^@/, "").trim().normalize("NFC");
    const length = [...query].length;
    const wrong =
      length < 2 ? "search.error.tooShort" : length > 100 ? "search.error.malformed" : null;
    setFieldError(wrong);
    if (wrong === null) {
      // The results stand where the keyboard is, and it would come back with this tab.
      Keyboard.dismiss();
      run(query, (search?.asked ?? 0) + 1, sort, false);
    }
    // Nothing is sent, and a search that was being read stops with it.
    else if (first.kind === "loading") stop();
  };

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
            setFieldError(null);
            if (refused || text.trim() === "") stop();
          }}
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          returnKeyType="search"
          onSubmitEditing={submit}
          {...(error !== null && { error: intl.formatMessage({ id: error }) })}
        />
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "search.go" })}
          onPress={submit}
          disabled={first.kind === "loading"}
        />
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "search.privacy" })}
        </Text>
      </Panel>

      {active && (items.length > 0 || search.resorted) && (
        <View
          style={{
            flexDirection: "row",
            gap: theme.space.sm,
            flexWrap: "wrap",
            alignItems: "center",
          }}
        >
          {SORTS.map(([order, label]) => (
            <PillButton
              key={order}
              variant={sort === order ? "primary" : "outline"}
              active={sort === order}
              label={intl.formatMessage({ id: label })}
              onPress={() => {
                if (order === sort) return;
                setSort(order);
                run(search.query, search.asked, order, true);
              }}
            />
          ))}
        </View>
      )}

      {first.kind === "loading" && (
        <Text tone="muted" aria-live="polite" testID="search-loading">
          {intl.formatMessage({ id: "search.loading" })}
        </Text>
      )}

      {active && problem !== null && (
        <ProblemNotice
          problem={problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => run(search.query, search.asked, sort, search.resorted),
          }}
          testID="search-error"
        />
      )}

      {first.kind === "ready" && items.length === 0 && (
        <Panel gap="sm" testID="search-empty">
          <Text>{intl.formatMessage({ id: "search.empty" })}</Text>
        </Panel>
      )}

      {items.length > 0 && (
        <View style={{ gap: theme.space.md }} testID="search-results">
          {items.map(({ id, profile }) => (
            <ResultRow key={id} ref={rowRef(id)} profile={profile} />
          ))}
          {more.kind === "loading" && (
            <Text tone="muted">{intl.formatMessage({ id: "search.loadingMore" })}</Text>
          )}
          {more.kind === "error" && (
            <ProblemNotice
              problem={more.problem}
              action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: showMore }}
            />
          )}
          {more.kind === "idle" && (
            <PillButton label={intl.formatMessage({ id: "search.showMore" })} onPress={showMore} />
          )}
          {more.kind === "end" && (
            <Text tone="muted" testID="search-end">
              {intl.formatMessage({ id: "search.end" })}
            </Text>
          )}
        </View>
      )}

      {active && <FoundOrganisations key={search.asked} api={api} query={search.query} />}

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
