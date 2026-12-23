import { Panel, Text } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { Section } from "../members/Section";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import type { AccountApi } from "../session/controller";
import { storesFor } from "../state/accountStores";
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
  const linkTo = useLinkTo();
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
        {({ id, name, website }) => (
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
        )}
      </PagedEntries>
    </Section>
  );
}
