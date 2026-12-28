import { PillButton, Text } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { isolate } from "../i18n/isolate";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { personByline } from "../people/PeopleList";
import type { AccountApi } from "../session/controller";
import type { PartsShown } from "./parts";
import { termsHref } from "./routes";
import { type Shown, whoOf } from "./TermsScreen";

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

/**
 * Says of each side whose signature of the terms only the hub still knows that
 * it is so. If it is the reader's own organisation, it leads to the terms, for
 * both sides to sign them again.
 */
export function SignersGone({
  read: { shown, signersGone, isUnproven, partnership },
  request,
  organisation,
}: {
  read: PartsShown;
  request: string;
  organisation: string | null;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const nameOf = whoOf(shown, intl, "collaborations.terms.nobody");
  const own = isolate(shown.own ?? "");
  return (
    <>
      {signersGone.map((side) => (
        <Text key={side}>
          {intl.formatMessage(
            { id: "collaborations.parts.signerGone" },
            { who: nameOf(side) ?? own },
          )}
        </Text>
      ))}
      {isUnproven && (
        <>
          <Text>
            {intl.formatMessage(
              { id: "collaborations.parts.signAgain" },
              { organisation: own, isMonthly: partnership !== null },
            )}
          </Text>
          <PillButton
            label={intl.formatMessage({ id: "collaborations.parts.openTerms" })}
            {...linkTo(termsHref(request, organisation))}
          />
        </>
      )}
    </>
  );
}
