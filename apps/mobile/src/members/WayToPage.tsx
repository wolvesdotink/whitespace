import { PillButton, Text } from "@whitespace/ui";
import type { Href } from "expo-router";
import { useCallback, useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi, Outcome } from "../session/controller";

/** For the members of an organisation or project: the way to its public page, or to what `label` says. */
export function WayToPage({ href, label }: { href: Href; label?: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <View style={{ flexDirection: "row" }}>
      <PillButton
        {...linkTo(href)}
        label={label ?? intl.formatMessage({ id: "organisation.seePublicPage" })}
      />
    </View>
  );
}

/**
 * How many follow the page `id`. The hub answers only its members, so only
 * their screens show it. Where the hub counts none for the reader, as while it
 * lets nobody follow an organisation, there is nothing to say.
 */
export function PageFollowers({ api, id }: { api: AccountApi; id: string }) {
  const intl = useIntl();
  const [answer, setAnswer] = useState<Outcome<number> | null>(null);
  const read = useCallback(async () => {
    setAnswer(null);
    setAnswer(await api.readPageFollowers(id));
  }, [api, id]);
  useEffect(() => void read(), [read]);
  if (answer === null || (!answer.ok && answer.problem.kind === "page_gone")) return null;
  return answer.ok ? (
    <Text testID="page-followers">
      {intl.formatMessage({ id: "organisation.followers" }, { count: answer.value })}
    </Text>
  ) : (
    <ProblemNotice
      problem={answer.problem}
      action={{ label: intl.formatMessage({ id: "common.tryAgain" }), onPress: () => void read() }}
    />
  );
}
