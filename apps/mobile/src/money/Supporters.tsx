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
import { bylinesOf } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { useRead } from "./useRead";

const WORDS = {
  empty: "money.supporters.empty",
  rule: null,
  loading: "money.supporters.loading",
  more: "money.supporters.more",
  loadingMore: "money.supporters.loadingMore",
} as const;

/** The way from the page of an account or a project to who supports it. Nothing where the hub names nobody. */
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
  const [list] = useState(
    () =>
      new PagedList(async (cursor) => {
        const page = await api.money.readSupporters(account, cursor);
        if (!page.ok) return page;
        const bylines = await bylinesOf(
          api,
          page.value.items.map(({ id }) => id),
        );
        const items = page.value.items.map(({ id }) => ({
          id,
          byline: bylines.get(id) ?? ({ kind: "unknown" } as const),
        }));
        return { ok: true, value: { ...page.value, items } };
      }),
  );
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
        {({ id, byline }) => (
          <Panel testID="supporter">
            <BylineView byline={bylineOf(byline, intl, (handle) => linkTo(pageHref(handle, id)))} />
          </Panel>
        )}
      </PagedEntries>
    </ActionScreen>
  );
}

const PANEL_WORDS = {
  account: {
    title: "money.supporters.own",
    question: "money.supporters.question",
    means: "money.supporters.means",
  },
  project: {
    title: "money.supporters.project",
    question: "money.supporters.projectQuestion",
    means: "money.supporters.projectMeans",
  },
} as const;

/**
 * Whether everybody reads who supports `of`, as it is now, and the choice of
 * its owner. The words for an account say "you" to an organisation too, as
 * the page around them does.
 */
export function SupportersPanel({
  api,
  of,
  kind = "account",
  shown,
  again,
}: {
  api: AccountApi;
  /** The id of the account or of the project. */
  of: string;
  kind?: keyof typeof PANEL_WORDS;
  shown: boolean;
  again: () => Promise<unknown>;
}) {
  const intl = useIntl();
  const words = PANEL_WORDS[kind];
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const choose = async (wish: boolean) => {
    setAsking(true);
    setProblem(null);
    const saved = await api.money.showSupporters(of, wish);
    if (saved.ok) await again();
    else setProblem(saved.problem);
    setAsking(false);
  };
  return (
    <Panel gap="lg">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: words.title })}
      </Text>
      <Choices
        testID="show-supporters"
        question={intl.formatMessage({ id: words.question })}
        description={[intl.formatMessage({ id: words.means })]}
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
