import { Panel, Text } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type FocusTarget, refocus } from "../components/focus";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Section } from "../members/Section";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import type { FoundOrganisation } from "./api";
import { organisationPageHref } from "./routes";

const WORDS: EntriesWords = {
  loading: "organisationSearch.loading",
  empty: "organisationSearch.empty",
  more: "organisations.more",
  loadingMore: "organisations.loadingMore",
};

/**
 * The organisations with a public page whose name matches `query`, read when
 * it mounts and dropped when it leaves the screen. Another search takes
 * another `key`.
 */
export function FoundOrganisations({ api, query }: { api: AccountApi; query: string }) {
  const intl = useIntl();
  const { announcer } = storesFor(api);
  const [stop] = useState(() => new AbortController());
  const [list] = useState(
    () =>
      new PagedList<FoundOrganisation>((cursor) =>
        api.organisations.search(query, cursor, stop.signal),
      ),
  );
  useEffect(() => {
    void list.load().then(() => {
      const { first, items } = list.getSnapshot();
      if (stop.signal.aborted || first.kind !== "ready") return;
      announcer.say(items.length === 0 ? WORDS.empty : "organisationSearch.announce");
    });
    return () => stop.abort();
  }, [list, stop, announcer]);
  return (
    <Section title={intl.formatMessage({ id: "organisations.title" })}>
      <Text variant="caption" tone="muted">
        {intl.formatMessage({ id: "organisationSearch.rule" })}
      </Text>
      <PagedEntries list={list} words={WORDS} testID="found-organisations">
        {(found) => <FoundPanel {...found} />}
      </PagedEntries>
    </Section>
  );
}

/** The way to the public page of an organisation, which its website tells from others of its name. */
function FoundPanel({ id, name, website }: FoundOrganisation) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel>
      <BylineView
        byline={{
          // The space keeps the name apart from the website where both are read as one text.
          name: `${name} `,
          handle: website,
          open: {
            label: intl.formatMessage(
              { id: "organisationSearch.open" },
              { name: isolate(name), website: isolate(website) },
            ),
            ...linkTo(organisationPageHref(id)),
          },
        }}
      />
    </Panel>
  );
}

/**
 * The organisations a person shows on their profile. The own ones are read
 * whenever the screen comes to the front. Those of another account are read
 * once: the time between two reads would tell the hub how long the person
 * looked. Nothing for a person who shows none: they may hide one.
 */
export function ShownOrganisations({ api, account }: { api: AccountApi; account: string }) {
  const intl = useIntl();
  const own = account === api.account;
  const focused = useIsFocused();
  const [list] = useState(
    () =>
      new PagedList<FoundOrganisation>((cursor) => api.organisations.readShownBy(account, cursor)),
  );
  useEffect(() => {
    if (focused) void (own ? list.refresh() : list.load());
  }, [list, focused, own]);
  const { first, items } = useSnapshot(list);
  // What failed stays while "Try again" runs, so that its button keeps the focus.
  const [retried, setRetried] = useState<Problem | null>(null);
  const start = useRef<FocusTarget>(null);
  const failed = first.kind === "error" ? first.problem : retried;
  if (items.length === 0 && failed === null) return null;
  const retry = async () => {
    setRetried(failed);
    await list.refresh();
    setRetried(null);
    refocus(start.current);
  };
  return (
    <Section title={intl.formatMessage({ id: "organisations.title" })} start={start}>
      {items.length === 0 && failed !== null ? (
        <ProblemNotice
          problem={failed}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void retry(),
            disabled: retried !== null,
          }}
        />
      ) : (
        <PagedEntries list={list} words={WORDS} testID="shown-organisations">
          {(found) => <FoundPanel {...found} />}
        </PagedEntries>
      )}
    </Section>
  );
}
