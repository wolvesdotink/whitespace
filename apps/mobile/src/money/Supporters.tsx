import { Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { Choices } from "../components/Choices";
import { PagedEntries } from "../components/PagedEntries";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { bylineOf } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import type { AccountApi, ReaderApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { useList } from "./SupportLists";
import { useRead } from "./useRead";

const WORDS = {
  empty: "money.supporters.empty",
  rule: null,
  loading: "money.supporters.loading",
  more: "money.supporters.more",
  loadingMore: "money.supporters.loadingMore",
} as const;

/** The way from an account's page to who supports it. Nothing where the hub names nobody. */
export function SupportersLink({ api, account }: { api: ReaderApi; account: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const read = useCallback(() => api.money.readSupporters(account, null), [api, account]);
  const [answer] = useRead(read, false);
  if (!answer?.ok || answer.value.items.length === 0) return null;
  return (
    <View style={{ width: "100%", alignItems: "flex-start" }}>
      <PillButton
        {...linkTo({ pathname: "/supporters/[account]", params: { account } })}
        label={intl.formatMessage({ id: "money.supporters.title" })}
      />
    </View>
  );
}

/** Who gave to `account` and lets everybody know. It says no amount, no date and no number. */
export function SupportersScreen({ api, account }: { api: ReaderApi; account: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const leave = useLeave();
  const read = (cursor: string | null) => api.money.readSupporters(account, cursor);
  const list = useList(api, read, ({ id }) => id);
  useEffect(() => {
    void list.refresh();
  }, [list]);
  return (
    <ActionScreen testID="supporters" back={leave}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "money.supporters.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "money.supporters.intro" })}</Text>
      <PagedEntries list={list} words={WORDS} testID="supporters">
        {({ id, other }) =>
          other && (
            <Panel testID="supporter">
              <BylineView
                byline={bylineOf(other.byline, intl, (handle) => linkTo(pageHref(handle, id)))}
              />
            </Panel>
          )
        }
      </PagedEntries>
    </ActionScreen>
  );
}

/** Whether everybody reads who supports this account, as it is now, and the choice. */
export function SupportersPanel({
  api,
  shown,
  again,
}: {
  api: AccountApi;
  shown: boolean;
  again: () => Promise<unknown>;
}) {
  const intl = useIntl();
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const choose = async (wish: boolean) => {
    setAsking(true);
    setProblem(null);
    const saved = await api.money.showSupporters(api.account, wish);
    if (saved.ok) await again();
    else setProblem(saved.problem);
    setAsking(false);
  };
  return (
    <Panel gap="lg">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "money.supporters.own" })}
      </Text>
      <Choices
        testID="show-supporters"
        question={intl.formatMessage({ id: "money.supporters.question" })}
        description={[intl.formatMessage({ id: "money.supporters.means" })]}
      >
        {[true, false].map((choice) => (
          <PillButton
            key={`${choice}`}
            label={intl.formatMessage({ id: choice ? "money.yes" : "money.no" })}
            variant={shown === choice ? "primary" : "outline"}
            active={shown === choice}
            disabled={asking}
            onPress={() => void choose(choice)}
          />
        ))}
      </Choices>
      {problem && <ProblemNotice problem={problem} testID="supporters-problem" />}
    </Panel>
  );
}
