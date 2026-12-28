import { Panel } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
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
import { pictureOf } from "../state/pictures";
import { type SearchText, useFoundList } from "../state/useFoundList";
import type { FoundOrganisation } from "./api";
import { organisationPageHref } from "./routes";

const SAID = { found: "organisationSearch.announce", empty: "organisationSearch.empty" } as const;
const WORDS: EntriesWords = {
  loading: "organisationSearch.loading",
  empty: SAID.empty,
  rule: "organisationSearch.rule",
  more: "organisations.more",
  loadingMore: "organisations.loadingMore",
};

/** The organisations with a public page whose name matches `search`. */
export function FoundOrganisations({ api, search }: { api: AccountApi; search: SearchText }) {
  const intl = useIntl();
  return (
    <Section title={intl.formatMessage({ id: "organisations.title" })}>
      <FoundList api={api} search={search}>
        {(found) => <FoundPanel {...found} />}
      </FoundList>
    </Section>
  );
}

/** The same list, with `children` for each organisation. */
export function FoundList({
  api,
  search,
  children,
}: {
  api: AccountApi;
  search: SearchText;
  children: (found: FoundOrganisation) => ReactNode;
}) {
  const make = useCallback(
    (signal: AbortSignal) =>
      new PagedList<FoundOrganisation>((cursor) =>
        api.organisations.search(search.query, cursor, signal),
      ),
    [api, search],
  );
  const list = useFoundList(storesFor(api).announcer, make, SAID);
  return (
    <PagedEntries list={list} words={WORDS} testID="found-organisations">
      {children}
    </PagedEntries>
  );
}

/** The way to the public page of an organisation, which its website tells from others of its name. */
function FoundPanel({ id, name, website, picture }: FoundOrganisation) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel>
      <BylineView
        byline={{
          // The space keeps the name apart from the website where both are read as one text.
          name: `${name} `,
          ...pictureOf(id, picture),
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
