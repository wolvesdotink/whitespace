import { Panel, Text } from "@whitespace/ui";
import { useIntl } from "react-intl";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { Heading } from "../screens/Heading";

/** Who the hub says this member is: the staff id and the roles, by name. */
export default function Overview() {
  const t = useText();
  const intl = useIntl();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  const { staff, roles } = step.me;
  return (
    <>
      <Heading>{t("home.title")}</Heading>
      <Panel>
        <Text>{t("home.staff_id", { staff })}</Text>
        <Text testID="roles">
          {roles.length === 0
            ? t("home.no_roles")
            : t("home.roles", { roles: intl.formatList(roles.map((role) => t(`role.${role}`))) })}
        </Text>
      </Panel>
    </>
  );
}
