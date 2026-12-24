import { Panel, PillButton, Text } from "@whitespace/ui";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { HeldChoice, type HeldSetting } from "../components/HeldChoice";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Readers } from "../session/controller";

const READERS: HeldSetting<Readers> = {
  choices: [
    { value: "everybody", label: "readers.everybody", holds: "readers.nowEverybody" },
    { value: "signed_in", label: "readers.signedIn", holds: "readers.nowSignedIn" },
  ],
  read: (api) => api.readReaders(),
  save: (api, wanted) => api.setReaders(wanted),
};

const LIMITS = [
  "readers.limitCollected",
  "readers.limitOpenPage",
  "readers.limitPhoto",
  "readers.limitLink",
] as const;

/** The account screen's way to `ReadersScreen`. */
export function ReadersPanel({ disabled }: { disabled: boolean }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel gap="lg">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "readers.title" })}
      </Text>
      <Text>{intl.formatMessage({ id: "readers.accountBody" })}</Text>
      <PillButton
        label={intl.formatMessage({ id: "readers.link" })}
        {...linkTo("/who-can-see")}
        disabled={disabled}
      />
    </Panel>
  );
}

/** Shows and changes who can see what the account publishes. */
export function ReadersScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const leave = useLeave("/account");
  const [limits, setLimits] = useState(false);
  return (
    <ActionScreen testID="who-can-see" back={leave}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "readers.title" })}
      </Text>
      <Panel gap="lg">
        <Text>{intl.formatMessage({ id: "readers.covers" })}</Text>
        <HeldChoice
          api={api}
          setting={READERS}
          question="readers.question"
          description={["readers.closes", "readers.accountsStill"]}
          testID="readers"
        />
      </Panel>
      <Panel gap="lg">
        <PillButton
          label={intl.formatMessage({ id: "readers.limits" })}
          expanded={limits}
          onPress={() => setLimits(!limits)}
        />
        {limits && LIMITS.map((id) => <Text key={id}>{intl.formatMessage({ id })}</Text>)}
      </Panel>
    </ActionScreen>
  );
}
