import { Panel, Text } from "@whitespace/ui";
import { useCallback, useState } from "react";
import { useIntl } from "react-intl";
import { OrderButtons } from "../components/OrderButtons";
import { type EntriesWords, PagedEntries } from "../components/PagedEntries";
import { isolate } from "../i18n/isolate";
import { Section } from "../members/Section";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import type { AccountApi, SearchOrder } from "../session/controller";
import { storesFor, useSnapshot } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { pictureOf } from "../state/pictures";
import { type SearchText, useFoundList } from "../state/useFoundList";
import type { FoundProject } from "./api";
import { projectPageHref } from "./routes";

const ORDERS = [
  ["newest", "projectSearch.sortNewest"],
  ["oldest", "projectSearch.sortOldest"],
] as const;
const SAID = { found: "projectSearch.announce", empty: "projectSearch.empty" } as const;
const WORDS: Omit<EntriesWords, "rule"> = {
  loading: "projectSearch.loading",
  empty: SAID.empty,
  more: "projects.more",
  loadingMore: "projects.loadingMore",
};

/** The public projects whose name matches `search`, in the order the person chooses. */
export function FoundProjects({ api, search }: { api: AccountApi; search: SearchText }) {
  const intl = useIntl();
  const [order, setOrder] = useState<SearchOrder>("newest");
  const make = useCallback(
    (signal: AbortSignal) =>
      new PagedList<FoundProject>((cursor) =>
        api.projects.search(search.query, order, cursor, signal),
      ),
    [api, search, order],
  );
  const list = useFoundList(storesFor(api).announcer, make, SAID);
  const { first, items } = useSnapshot(list);
  const rule = order === "newest" ? "projectSearch.ruleNewest" : "projectSearch.ruleOldest";
  return (
    <Section title={intl.formatMessage({ id: "projects.title" })}>
      {(first.kind !== "ready" || items.length > 0) && (
        <OrderButtons orders={ORDERS} chosen={order} onChoose={setOrder} />
      )}
      <PagedEntries list={list} words={{ ...WORDS, rule }} testID="found-projects">
        {(found) => <FoundPanel {...found} />}
      </PagedEntries>
    </Section>
  );
}

/** The way to the page of a project, whose description tells it from others of its name. */
function FoundPanel({ id, name, description, picture }: FoundProject) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const what = intl.formatMessage({ id: "people.project" });
  return (
    <Panel gap="sm">
      <BylineView
        byline={{
          name,
          ...pictureOf(id, picture),
          open: {
            label: intl.formatMessage({ id: "people.openPage" }, { name: isolate(name), what }),
            ...linkTo(projectPageHref(id)),
          },
        }}
      />
      {description !== "" && (
        <Text tone="muted" numberOfLines={3}>
          {description}
        </Text>
      )}
    </Panel>
  );
}
