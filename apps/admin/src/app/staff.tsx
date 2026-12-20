import type { components } from "@whitespace/api-client";
import type { StaffClient } from "@whitespace/crypto";
import { List, Notice, Panel, Text } from "@whitespace/ui";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { type Me, useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { Heading } from "../screens/Heading";
import { type Refusal, refusalOf } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";

type Member = components["schemas"]["Member"];

/** The Staff section: every member with their roles, read only. */
export default function Staff() {
  const t = useText();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  const allowed = sectionsFor(step.me.permissions).some((section) => section.href === "/staff");
  return (
    <>
      <Heading>{t("staff.title")}</Heading>
      {allowed ? (
        <Members me={step.me} client={step.client} />
      ) : (
        <Text>{t("staff.not_in_role")}</Text>
      )}
    </>
  );
}

function Members({ me, client }: { me: Me; client: StaffClient }) {
  const t = useText();
  const intl = useIntl();
  const [read, setRead] = useState<Member[] | Refusal | null>(null);
  useEffect(() => {
    client
      .members()
      .then((answer) => setRead(answer.ok ? answer.data.members : refusalOf(answer.error)));
  }, [client]);
  if (read === null) return <Text>{t("loading")}</Text>;
  if (typeof read === "string") return <Notice text={t(read)} />;
  const line = (member: Member) => {
    const values = {
      staff: member.staff === me.staff ? t("staff.you", { staff: member.staff }) : member.staff,
      roles:
        member.roles.length === 0
          ? t("staff.no_roles")
          : intl.formatList(member.roles.map((role) => t(`role.${role}`))),
    };
    return t(member.revoked_at === null ? "staff.member" : "staff.member_revoked", values);
  };
  return (
    <Panel>
      <List testID="members" items={read.map(line)} />
    </Panel>
  );
}
