import { Panel, Text } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import type { AccountApi, Disclosure } from "../session/controller";
import type { Problem } from "../session/problems";
import { useSnapshot } from "../state/accountStores";
import type { PagedList } from "../state/pagedList";
import { UNKNOWN_LANGUAGE } from "./DecisionsPage";
import type { StatementEntry } from "./read";

/**
 * What Whitespace gave authorities about the account, or about `organisation`,
 * as far as it told them of it. Nothing where there is nothing. An authority
 * can forbid to tell, and the hub never says that it did. It is read after
 * each answer to `list`, which stands below, and says nothing of its own
 * failure while the list shows one: a hub that is away has one notice and one
 * "Try again", those of the list.
 */
export function Disclosures({
  api,
  organisation,
  list,
}: {
  api: AccountApi;
  organisation: string | undefined;
  list: PagedList<StatementEntry>;
}) {
  const intl = useIntl();
  const [read, setRead] = useState<readonly Disclosure[] | Problem>([]);
  const listed = useSnapshot(list).first.kind;
  const shown = useRef(false);
  const load = useCallback(async () => {
    const answer = await api.readDisclosures(organisation);
    if (shown.current) setRead(answer.ok ? answer.value : answer.problem);
  }, [api, organisation]);
  useFocusEffect(
    useCallback(() => {
      shown.current = true;
      if (listed === "ready" || listed === "error") void load();
      return () => {
        shown.current = false;
      };
    }, [load, listed]),
  );
  if (!("length" in read)) {
    if (listed !== "ready") return null;
    return (
      <ProblemNotice
        problem={read}
        action={{
          label: intl.formatMessage({ id: "common.tryAgain" }),
          onPress: () => void load(),
        }}
      />
    );
  }
  const voice = organisation === undefined ? "own" : "organisation";
  return read.map(({ given_at, order, order_id, sections }) => (
    <Panel key={order_id} gap="md" testID="disclosure">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "disclosures.title" }, { voice })}
      </Text>
      <Text>
        {intl.formatMessage(
          { id: "disclosures.order" },
          {
            date: new Date(order.received_at * 1000),
            authority: isolate(order.authority),
            country: order.country,
            reference: isolate(order.reference),
            law: isolate(order.legal_basis),
          },
        )}
      </Text>
      <Text>
        {intl.formatMessage(
          { id: "disclosures.given" },
          { voice, date: new Date(given_at * 1000) },
        )}
      </Text>
      {sections.map((section) => (
        <Text key={section}>
          {intl.formatMessage({ id: "disclosures.section" }, { section, voice })}
        </Text>
      ))}
      <Text tone="muted">{intl.formatMessage({ id: "disclosures.redress" })}</Text>
      <Text {...UNKNOWN_LANGUAGE}>{order.redress}</Text>
      <Text variant="caption" tone="muted" selectable>
        {intl.formatMessage({ id: "statements.reference" }, { caseId: order_id })}
      </Text>
    </Panel>
  ));
}
