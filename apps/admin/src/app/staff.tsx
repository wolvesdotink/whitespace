import type { components } from "@whitespace/api-client";
import type { StaffClient, StaffRole } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { Notice, Panel, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { type Me, useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { Heading } from "../screens/Heading";
import { ChangeForm, type ChangeResult } from "../staff/ChangeForm";
import {
  type Action,
  addedText,
  afterOf,
  type ChangeRefusal,
  currentKeys,
  keyLine,
  sameAction,
  shortKeyId,
} from "../staff/change";
import { EnrolForm } from "../staff/EnrolForm";
import { rolesDiffer } from "../staff/enrol";
import { type Refusal, readsMeAgain, refusalOf } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";

type Member = components["schemas"]["Member"];

/**
 * The last enrolment of this visit: the staff id the hub answered and the
 * roles last sent for that member, at enrolment or by a change since.
 */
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
      {/* A new key when the roles close the section, so the heading takes focus again. */}
      <Heading key={String(allowed)}>{t("staff.title")}</Heading>
      {allowed ? (
        <Members me={step.me} client={step.client} keyId={step.keyId} />
      ) : (
        <Text>{t("staff.not_in_role")}</Text>
      )}
    </>
  );
}

/** Where focus goes once a change form closes: its row, or the button that opened it. */
interface Focus {
  readonly staff: string;
  readonly to: "row" | Action;
}

/**
 * The list is the hub's answer to `GET /staff/members`, read when the
 * section opens and again after each enrolment and each change, so it shows
 * the members as the hub holds them; the list read last stays until the
 * next answer replaces it. Rows are keyed by staff id, so a row keeps focus
 * across a read.
 */
function Members({ me, client, keyId }: { me: Me; client: StaffClient; keyId: string }) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { announce, readMe } = useDevice();
  const [read, setRead] = useState<Member[] | Refusal | null>(null);
  const [reads, setReads] = useState(0);
  const [enrolled, setEnrolled] = useState<Enrolled | null>(null);
  const [open, setOpen] = useState<{ staff: string; action: Action } | null>(null);
  // The sentence at a row after its form closed: the list was out of date,
  // or the owner's own change stands and the app could not read their roles again.
  const [note, setNote] = useState<{
    staff: string;
    refusal: ChangeRefusal | (AdminMessageId & "change.me_unread");
  } | null>(null);
  const [focus, setFocus] = useState<Focus | null>(null);
  const row = useRef<ComponentRef<typeof View>>(null);
  const button = useRef<ComponentRef<typeof Pressable>>(null);
  const count = enrolled?.count ?? 0;
  useEffect(() => {
    // `reads` names the read: each enrolment and each change reads the list again.
    void reads;
    let current = true;
    client.members().then((answer) => {
      if (!current) return;
      const next = answer.ok ? answer.data.members : refusalOf(answer.error);
      setRead(next);
      if (typeof next === "string" && readsMeAgain(next)) void readMe();
    });
    return () => {
      current = false;
    };
  }, [client, reads, readMe]);
  useEffect(() => {
    webElement((focus?.to === "row" ? row : button).current)?.focus();
  }, [focus]);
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
  const close = (staff: string, result: ChangeResult) => {
    setOpen(null);
    setReads((n) => n + 1);
    setFocus({ staff, to: "row" });
    if ("stale" in result) return setNote({ staff, refusal: result.stale });
    const { change } = result;
    if (change.kind === "roles" && enrolled?.staff === staff) {
      setEnrolled({ ...enrolled, roles: change.roles });
    }
    const after = afterOf(change, me.staff, result.held);
    announce(after.announce);
    if (after.readMe) {
      void readMe().then((read) => read || setNote({ staff, refusal: "change.me_unread" }));
    }
  };
  const members = Array.isArray(read) ? read : null;
  /** The button that opens `action` on the row of `member`. */
  const actionButton = (member: Member, action: Action, label: string, name: string) => (
    <PillButton
      key={action.kind}
      ref={
        focus?.staff === member.staff && focus.to !== "row" && sameAction(focus.to, action)
          ? button
          : null
      }
      label={label}
      name={name}
      onPress={() => {
        setNote(null);
        setOpen({ staff: member.staff, action });
      }}
    />
  );
  const wrap = {
    flexDirection: "row",
    flexWrap: "wrap",
    alignItems: "center",
    gap: theme.space.sm,
  } as const;
  const held = enrolled && members?.find((member) => member.staff === enrolled.staff);
  return (
    <>
      {read === null ? (
        <Text>{t("loading")}</Text>
      ) : typeof read === "string" ? (
        <Notice text={t(read)} />
      ) : (
        <Panel>
          <View testID="members" role="list" style={{ gap: theme.space.lg }}>
            {read.map((member) => (
              <View
                key={member.staff}
                ref={focus?.staff === member.staff ? row : null}
                tabIndex={-1}
                role="listitem"
                style={{ gap: theme.space.sm }}
              >
                <Text testID="member">{line(member)}</Text>
                {member.revoked_at === null &&
                  (currentKeys(member).length === 0 ? (
                    <Text>{t("keys.none")}</Text>
                  ) : (
                    currentKeys(member).map((key) => (
                      <View key={key.key_id} testID="key" style={wrap}>
                        <Text>{keyLine(t, intl, key, keyId)}</Text>
                        {open === null &&
                          actionButton(
                            member,
                            { kind: "revoke_key", keyId: key.key_id },
                            t("keys.revoke"),
                            t("keys.revoke_name", {
                              key: shortKeyId(key.key_id),
                              added: addedText(intl, key.enrolled_at),
                              staff: member.staff,
                            }),
                          )}
                      </View>
                    ))
                  ))}
                {note?.staff === member.staff && <Notice text={t(note.refusal)} />}
                {open?.staff === member.staff ? (
                  <ChangeForm
                    client={client}
                    member={member}
                    action={open.action}
                    self={member.staff === me.staff}
                    ownKeyId={keyId}
                    onCancel={() => {
                      setOpen(null);
                      setFocus({ staff: member.staff, to: open.action });
                    }}
                    onDone={(result) => close(member.staff, result)}
                  />
                ) : (
                  open === null &&
                  member.revoked_at === null && (
                    <View style={wrap}>
                      {(["roles", "add_key", "revoke"] as const).map((kind) =>
                        actionButton(
                          member,
                          { kind },
                          t(`change.${kind}`),
                          t(`change.${kind}_name`, { staff: member.staff }),
                        ),
                      )}
                    </View>
                  )
                )}
              </View>
            ))}
          </View>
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
          setReads((n) => n + 1);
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
