import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { isolate } from "../i18n/isolate";
import { organisationMoneyHref } from "../money/routes";
import { useRead, useReadOnReturn } from "../money/useRead";
import { useReceiving } from "../money/useReceiving";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi } from "../session/controller";

type Payer = {
  api: AccountApi;
  organisation: string;
  /** Its name. */
  own: string | null;
  /** Whether it stands above a signature, which needs none of this. */
  signs?: boolean;
};

/**
 * What has to happen before an organisation can pay: the payment provider
 * checks it. An owner reads how far that is, with the way there, and nothing
 * once it is done. An admin reads that an owner has to do it, without the
 * state, which the hub tells owners alone.
 */
export function PayerSetUp({ isOwner, ...payer }: Payer & { isOwner: boolean }) {
  const intl = useIntl();
  if (isOwner) return <SetUpState {...payer} />;
  const organisation = isolate(payer.own ?? "");
  return (
    <Text testID="payer-set-up">
      {intl.formatMessage({ id: "collaborations.payer.byOwner" }, { organisation })}
    </Text>
  );
}

function SetUpState({ api, organisation, own, signs = false }: Payer) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const [answer, again] = useRead(useReceiving(api, organisation).readReceiving);
  // Whoever comes back from the setup reads what became of it.
  useReadOnReturn(again);
  const state = answer?.ok ? answer.value.state : "closed";
  if (state === "enabled" || state === "closed") return null;
  const id = `collaborations.payer.${state}` as const;
  return (
    <View testID="payer-set-up" style={{ gap: theme.space.md }}>
      <Text>{intl.formatMessage({ id }, { organisation: isolate(own ?? "") })}</Text>
      {signs && <Text>{intl.formatMessage({ id: "collaborations.payer.signs" })}</Text>}
      <PillButton
        label={intl.formatMessage({ id: "collaborations.payer.open" })}
        {...linkTo(organisationMoneyHref(organisation))}
      />
    </View>
  );
}
