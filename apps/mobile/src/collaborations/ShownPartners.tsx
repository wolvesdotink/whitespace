import { Panel } from "@whitespace/ui";
import { useCallback } from "react";
import { useIntl } from "react-intl";
import { ProblemNotice } from "../components/ProblemNotice";
import { Section } from "../members/Section";
import { useRead, useReadOnReturn } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { personByline } from "../people/PeopleList";
import type { AccountApi, Outcome } from "../session/controller";
import type { Person } from "../state/accountStores";
import { COLLABORATIONS_OFFERED } from "./offered";
import { sidesOf } from "./requests";

/** With whom the page of `account` shows partnerships, each with what names it. */
async function readPartners(
  api: AccountApi,
  account: string,
  isOrganisation: boolean,
): Promise<Outcome<readonly Person[]>> {
  if (!COLLABORATIONS_OFFERED) return { ok: true, value: [] };
  const answer = await api.collaborations.readPartners(account);
  if (!answer.ok) return answer;
  // An organisation pays, and a person publishes.
  const sides = answer.value.map((partner) => ({
    account: partner,
    isOrganisation: !isOrganisation,
  }));
  return { ok: true, value: [...(await sidesOf(api, sides)).values()] };
}

const nothing = async () => {};

/**
 * The partnerships that a page shows while a paid month runs. The own ones are
 * read again whenever the person comes back to the screen, those of another
 * page once, as `ShownOrganisations` does. Nothing for a page that shows none:
 * it may hide one.
 */
export function ShownPartners({
  api,
  account,
  isOrganisation = false,
}: {
  api: AccountApi;
  account: string;
  isOrganisation?: boolean;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [answer, again] = useRead(
    useCallback(() => readPartners(api, account, isOrganisation), [api, account, isOrganisation]),
    false,
  );
  useReadOnReturn(account === api.account ? again : nothing);
  if (answer === null || (answer.ok && answer.value.length === 0)) return null;
  return (
    <Section title={intl.formatMessage({ id: "collaborations.partnership.partners" })}>
      {answer.ok ? (
        answer.value.map((partner) => (
          <Panel key={partner.id} testID="shown-partner">
            <BylineView byline={personByline(partner, intl, linkTo)} />
          </Panel>
        ))
      ) : (
        <ProblemNotice
          problem={answer.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void again(),
          }}
        />
      )}
    </Section>
  );
}
