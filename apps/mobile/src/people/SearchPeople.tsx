import type { MessageId } from "@whitespace/i18n";
import { IconButton, Panel, PillButton, Text, TextField, useTheme } from "@whitespace/ui";
import {
  memo,
  type ReactElement,
  type Ref,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { useIntl } from "react-intl";
import { Keyboard, View } from "react-native";
import type { FocusTarget } from "../components/focus";
import { OrderButtons } from "../components/OrderButtons";
import { ProblemNotice } from "../components/ProblemNotice";
import { PROJECTS_OFFERED } from "../members/offered";
import { useLinkTo } from "../navigation/useLinkTo";
import { FoundOrganisations } from "../organisations/FoundOrganisations";
import { BylineView } from "../page/Timeline";
import { useShowMore } from "../page/useShowMore";
import { FoundProjects } from "../projects/FoundProjects";
import type { AccountApi, PublicProfile } from "../session/controller";
import { messageOf, refusesText } from "../session/problems";
import { storesFor, useLeaveOut, useSnapshot } from "../state/accountStores";
import { PagedList, type PageReader } from "../state/pagedList";
import { type SearchText, searchFor } from "../state/useFoundList";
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
  /** Counts the presses of the button: each one also asks for everything else again. */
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
 * Searches for people by name or handle, and under them for organisations and
 * projects by name. The search runs when the person presses Enter or the
 * button, never per keystroke. The requests are unsigned: the hub does not
 * learn who searched. A search that another one replaces is aborted, and
 * nothing shows its list any more.
 *
 * `onSearch` tells the parent which search shows, or null while none does.
 * `below` renders under all of it.
 */
export function SearchPeople({
  api,
  onSearch,
  below,
  act,
}: {
  api: AccountApi;
  onSearch: (search: SearchText | null) => void;
  below: ReactElement;
  /**
   * What a result offers in place of the link to its page, for a page that
   * the person must not leave. Organisations and projects are not searched then.
   */
  act?: (profile: PublicProfile) => ReactElement | null;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { announcer, blockStore } = storesFor(api);

  const [value, setValue] = useState("");
  // What to type and what is sent shows once the person begins, and stays: on
  // its way out it would move what they press next.
  const [begun, setBegun] = useState(false);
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
  const query = active ? search.query : null;
  const asked = search?.asked;
  // biome-ignore lint/correctness/useExhaustiveDependencies: `asked` makes a search of its own of each press, and another order of the people none.
  const text = useMemo(() => (query === null ? null : { query }), [query, asked]);
  useLayoutEffect(() => onSearch(text), [text, onSearch]);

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
    const { query, wrong = null } = searchFor(value);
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
      <View style={{ gap: theme.space.md }}>
        <Text variant={act === undefined ? "headline" : "title"} role="heading">
          {intl.formatMessage({ id: act === undefined ? "search.title" : "search.titlePeople" })}
        </Text>
        <TextField
          testID="search-field"
          capsule
          label={intl.formatMessage({ id: "search.label" })}
          {...(begun && { hint: intl.formatMessage({ id: "search.hint" }) })}
          onFocus={() => setBegun(true)}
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
          end={
            <IconButton
              variant="primary"
              icon="search"
              label={intl.formatMessage({ id: "search.go" })}
              onPress={submit}
              disabled={first.kind === "loading"}
            />
          }
        />
        {begun && (
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "search.privacy" })}
          </Text>
        )}
      </View>

      {active && (items.length > 0 || search.resorted) && (
        <OrderButtons
          orders={SORTS}
          chosen={sort}
          onChoose={(order) => {
            setSort(order);
            run(search.query, search.asked, order, true);
          }}
        />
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
            <ResultRow key={id} ref={rowRef(id)} profile={profile} act={act} />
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

      {act === undefined && text !== null && <FoundOrganisations api={api} search={text} />}
      {act === undefined && text !== null && PROJECTS_OFFERED && (
        <FoundProjects api={api} search={text} />
      )}

      {below}
    </View>
  );
}

/** One result. It renders again only when its own props change, not with every key typed above it. */
const ResultRow = memo(function ResultRow({
  profile,
  ref,
  act,
}: {
  profile: PublicProfile;
  ref: Ref<FocusTarget> | undefined;
  act: ((profile: PublicProfile) => ReactElement | null) | undefined;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { open, ...line } = bylineOf({ kind: "profile", profile }, intl, (handle) =>
    linkTo(pageHref(handle, profile.account)),
  );
  const link = act === undefined && open !== undefined ? { open } : {};
  return (
    <View ref={ref} tabIndex={-1}>
      <Panel gap="sm">
        <BylineView byline={{ ...line, ...link }} />
        {act?.(profile)}
      </Panel>
    </View>
  );
});
