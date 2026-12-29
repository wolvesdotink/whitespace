import type { TermsSide, TermsVersion } from "@whitespace/crypto";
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
import { type PartsShown, SIDES } from "./parts";
import { termsHref } from "./routes";
import { personLine, type Shown, whoOf } from "./TermsScreen";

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
 * Says that whoever signed the terms for the side `of` got a new key by email.
 * An organisation has no such way back, so the sentence names the person.
 */
export function SignerCameBack({
  shown,
  signed: { signers, cameBackAt },
  of,
}: {
  shown: Shown;
  signed: Pick<TermsVersion, "signers" | "cameBackAt">;
  of: TermsSide;
}) {
  const intl = useIntl();
  const at = cameBackAt[of];
  if (at === null) return null;
  const date = new Date(at * 1000);
  const nameOf = whoOf(shown, intl, "collaborations.terms.nobody");
  const side = nameOf(of) ?? isolate(shown.own ?? "");
  if (!shown.organisations[of])
    return (
      <Text>{intl.formatMessage({ id: "collaborations.cameBack.side" }, { who: side, date })}</Text>
    );
  const byline = shown.signers.get(signers[of] ?? "") ?? { kind: "unknown" };
  return (
    <Text>
      {intl.formatMessage(
        { id: "collaborations.cameBack.signer" },
        { person: personLine(byline, intl), organisation: side, date },
      )}
    </Text>
  );
}

/** The same for both sides of the terms that hold, on every page that acts on them. */
export function SignersCameBack({ read: { shown, signed } }: { read: PartsShown }) {
  if (signed === null) return null;
  return SIDES.map((of) => <SignerCameBack key={of} {...{ shown, signed, of }} />);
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
