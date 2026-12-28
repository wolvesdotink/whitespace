import { Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { isolate } from "../i18n/isolate";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { personByline } from "../people/PeopleList";
import type { AccountApi } from "../session/controller";
import type { Shown } from "./TermsScreen";

/** Says for whom a page acts, so that nobody answers or signs for the wrong side. */
export function ActsFor({ name }: { name: string }) {
  const intl = useIntl();
  return (
    <Text testID="acts-for">
      {intl.formatMessage({ id: "collaborations.actsFor" }, { organisation: isolate(name) })}
    </Text>
  );
}

/** The same for `organisation` by id. Without its name the page has no answer from the hub either, and says why. */
export function ActsForOne({ api, organisation }: { api: AccountApi; organisation: string }) {
  const read = useCallback(() => api.organisations.read(organisation), [api, organisation]);
  const [own] = useRead(read, false);
  return own?.ok ? <ActsFor name={own.value.name} /> : null;
}

/** For whom the reader acts, with whom the terms are, and whether a moderator removed the request. */
export function WithOther({ shown: { own, other, removed } }: { shown: Shown }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <>
      {own !== null && <ActsFor name={own} />}
      {other !== null && (
        <View>
          <Text variant="caption" tone="muted">
            {intl.formatMessage({ id: "collaborations.terms.with" })}
          </Text>
          <BylineView byline={personByline(other, intl, linkTo)} />
        </View>
      )}
      {removed && <Text>{intl.formatMessage({ id: "collaborations.removed" })}</Text>}
    </>
  );
}
