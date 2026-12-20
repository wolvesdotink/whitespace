import type { components } from "@whitespace/api-client";
import type { StaffClient, StaffRole } from "@whitespace/crypto";
import { List, Notice, Panel, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type Me, useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { Heading } from "../screens/Heading";
import { EnrolForm } from "../staff/EnrolForm";
import { rolesDiffer } from "../staff/enrol";
import { type Refusal, refusalOf } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";

type Member = components["schemas"]["Member"];

/** The last enrolment of this visit: the staff id the hub answered and the roles sent. */
interface Enrolled {
  readonly staff: string;
  readonly roles: readonly StaffRole[];
  /** Counts the enrolments, so each mounts a fresh form and a fresh result. */
  readonly count: number;
}

/** The Staff section: every member with their roles, and for owners the enrolment of a new one. */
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

/**
 * The list is the hub's answer to `GET /staff/members`, read when the
 * section opens and again after each enrolment, so it shows the new member
 * with the roles the hub holds; the list read last stays until the next
 * answer replaces it.
 */
function Members({ me, client }: { me: Me; client: StaffClient }) {
  const t = useText();
  const intl = useIntl();
  const { announce } = useDevice();
  const [read, setRead] = useState<Member[] | Refusal | null>(null);
  const [enrolled, setEnrolled] = useState<Enrolled | null>(null);
  const count = enrolled?.count ?? 0;
  useEffect(() => {
    // `count` names the read: each enrolment reads the list again.
    void count;
    let current = true;
    client.members().then((answer) => {
      if (current) setRead(answer.ok ? answer.data.members : refusalOf(answer.error));
    });
    return () => {
      current = false;
    };
  }, [client, count]);
  const roleNames = (roles: readonly StaffRole[]) =>
    roles.length === 0
      ? t("staff.no_roles")
      : intl.formatList(roles.map((role) => t(`role.${role}`)));
  const line = (member: Member) => {
    const values = {
      staff: member.staff === me.staff ? t("staff.you", { staff: member.staff }) : member.staff,
      roles: roleNames(member.roles),
    };
    return t(member.revoked_at === null ? "staff.member" : "staff.member_revoked", values);
  };
  const members = Array.isArray(read) ? read : null;
  const held = enrolled && members?.find((member) => member.staff === enrolled.staff);
  return (
    <>
      {read === null ? (
        <Text>{t("loading")}</Text>
      ) : typeof read === "string" ? (
        <Notice text={t(read)} />
      ) : (
        <Panel>
          <List testID="members" items={read.map(line)} />
        </Panel>
      )}
      {enrolled !== null && (
        <Result
          key={enrolled.count}
          staff={enrolled.staff}
          {...(held && rolesDiffer(enrolled.roles, held.roles) && { held: roleNames(held.roles) })}
        />
      )}
      <EnrolForm
        key={count}
        client={client}
        onEnrolled={(staff, roles) => {
          setEnrolled({ staff, roles, count: count + 1 });
          announce("enrol.done");
        }}
      />
    </>
  );
}

/**
 * The staff id of the member just enrolled, to give to them. Its heading
 * takes focus when it appears. `held` names the roles the member holds when
 * they differ from those sent: the key was enrolled already, and the hub
 * kept its roles.
 */
function Result({ staff, held }: { staff: string; held?: string }) {
  const t = useText();
  const theme = useTheme();
  const { announce } = useDevice();
  const heading = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    webElement(heading.current)?.focus();
  }, []);
  const copy = () => {
    navigator.clipboard.writeText(staff).then(
      () => announce("enrol.copied"),
      () => announce("enrol.copy_failed"),
    );
  };
  return (
    <>
      <View ref={heading} tabIndex={-1}>
        <Text variant="title" level={2}>
          {t("enrol.result")}
        </Text>
      </View>
      <Panel>
        <View style={{ gap: theme.space.md }}>
          <Text selectable testID="enrolled-staff">
            {staff}
          </Text>
          <Text>{t("enrol.hand_over")}</Text>
          {held !== undefined && <Notice text={t("enrol.roles_differ", { roles: held })} />}
          <View style={{ alignItems: "flex-start" }}>
            <PillButton label={t("enrol.copy")} onPress={copy} />
          </View>
        </View>
      </Panel>
    </>
  );
}
