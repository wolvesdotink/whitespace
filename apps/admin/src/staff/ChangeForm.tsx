// The form under a member's row that changes their roles or revokes them.
// What the owner chooses lives in this component's state only, and goes
// with it: the Staff section mounts it for one row at a time, and nothing
// of it reaches storage, the address or a cache.

import type { components } from "@whitespace/api-client";
import type { StaffClient, StaffRole } from "@whitespace/crypto";
import { Notice, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import {
  type Change,
  type ChangeRefusal,
  type Checked,
  checkedOf,
  dropsOwnOwner,
  questionOf,
  rolesChange,
  sentOf,
} from "./change";
import { RoleChoice } from "./RoleChoice";
import { readsMeAgain } from "./refusal";

type Member = components["schemas"]["Member"];

/** How a change form ends: the change stood, or a refusal said the list is out of date. */
export type ChangeResult = { readonly change: Change } | { readonly stale: ChangeRefusal };

/**
 * What the roles form says under its list: nothing chosen differs from the
 * roles held, or what the read before the question found.
 */
type Note = { readonly kind: "nothing" } | Extract<Checked, { kind: "moved" | "unread" }>;

/**
 * Where the change stands. `checking` reads the members before the
 * question, so the question names what the hub would change. `lost` keeps
 * the change sent without an answer: it may hold, and the hub answers the
 * same request sent again the same way, so "Try again" sends it.
 */
type Stage =
  | { readonly kind: "editing"; readonly note: Note | null }
  | { readonly kind: "checking" }
  | { readonly kind: "asking"; readonly change: Change; readonly refusal: ChangeRefusal | null }
  | { readonly kind: "sending"; readonly change: Change; readonly asked: boolean }
  | { readonly kind: "lost"; readonly change: Change; readonly refusal: ChangeRefusal | null };

export function ChangeForm({
  client,
  member,
  action,
  self,
  onCancel,
  onDone,
}: {
  client: StaffClient;
  member: Member;
  action: Change["kind"];
  /** Whether the member is the owner using this device. */
  self: boolean;
  onCancel: () => void;
  onDone: (result: ChangeResult) => void;
}) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { readMe } = useDevice();
  // The roles the form opened with, or the hub's once a read found them changed.
  const [base, setBase] = useState<readonly StaffRole[]>(member.roles);
  const [chosen, setChosen] = useState<readonly StaffRole[]>(member.roles);
  const [stage, setStage] = useState<Stage>(
    action === "revoke"
      ? { kind: "asking", change: { kind: "revoke", staff: member.staff }, refusal: null }
      : { kind: "editing", note: null },
  );
  const box = useRef<ComponentRef<typeof View>>(null);
  const question = useRef<ComponentRef<typeof View>>(null);
  const opened = useRef(false);
  const button = useRef<ComponentRef<typeof Pressable>>(null);
  const abort = useRef(new AbortController());
  useEffect(() => () => abort.current.abort(), []);
  useEffect(() => {
    // The question takes focus when it is asked, and again after a refusal;
    // the form when it opens on the roles; the button that sends when the
    // form comes back to it.
    if (stage.kind === "asking") webElement(question.current)?.focus();
    else if (!opened.current) webElement(box.current)?.focus();
    else if (stage.kind !== "sending") webElement(button.current)?.focus();
    opened.current = true;
  }, [stage.kind]);

  const send = async (change: Change, asked: boolean) => {
    setStage({ kind: "sending", change, asked });
    const { signal } = abort.current;
    const answer = await (change.kind === "revoke"
      ? client.revokeMember(change.staff, signal)
      : client.setRoles(change.staff, change.roles, signal));
    if (signal.aborted) return;
    if (answer.ok) return onDone({ change });
    const sent = sentOf(answer.error);
    switch (sent.kind) {
      case "lost":
        return setStage({ kind: "lost", change, refusal: null });
      case "stale":
        return onDone({ stale: sent.refusal });
      case "refused":
        if (readsMeAgain(sent.refusal)) void readMe();
        // A retry after a lost answer keeps the change: the first try may stand.
        return setStage(
          asked
            ? { kind: "asking", change, refusal: sent.refusal }
            : { kind: "lost", change, refusal: sent.refusal },
        );
    }
  };
  const ask = async () => {
    const change = rolesChange(member.staff, base, chosen);
    if (change === null) return setStage({ kind: "editing", note: { kind: "nothing" } });
    setStage({ kind: "checking" });
    const { signal } = abort.current;
    const answer = await client.members(signal);
    if (signal.aborted) return;
    const checked = checkedOf(answer.ok ? answer.data.members : answer.error, base, change);
    switch (checked.kind) {
      case "ask":
        return setStage({ kind: "asking", change, refusal: null });
      case "moved":
        // The owner chose against roles that are gone, so the hub's are ticked instead.
        setBase(checked.roles);
        setChosen(checked.roles);
        return setStage({ kind: "editing", note: checked });
      case "stale":
        return onDone({ stale: checked.refusal });
      case "unread":
        if (readsMeAgain(checked.refusal)) void readMe();
        return setStage({ kind: "editing", note: checked });
    }
  };

  const note = stage.kind === "editing" ? stage.note : null;
  const sending = stage.kind === "sending";
  const busy = sending || stage.kind === "checking";
  const refusal = stage.kind === "asking" || stage.kind === "lost" ? stage.refusal : null;
  // The change sent without an answer, while it is kept for a retry.
  const kept =
    stage.kind === "lost" || (stage.kind === "sending" && !stage.asked) ? stage.change : null;
  const busyLabel = t(action === "revoke" ? "change.revoking" : "change.saving");
  return (
    <View ref={box} tabIndex={-1} style={{ gap: theme.space.md }}>
      {action === "roles" && (
        <RoleChoice
          label={t("change.roles_of", { staff: member.staff })}
          chosen={chosen}
          onChange={(roles) => {
            setChosen(roles);
            if (note?.kind === "nothing") setStage({ kind: "editing", note: null });
          }}
          {...(note?.kind === "nothing" && { error: t("change.nothing") })}
          disabled={stage.kind !== "editing"}
        />
      )}
      {note?.kind === "moved" && (
        <Notice
          text={t("change.moved", {
            roles:
              note.roles.length === 0
                ? t("staff.no_roles")
                : intl.formatList(note.roles.map((role) => t(`role.${role}`))),
          })}
        />
      )}
      {note?.kind === "unread" && <Notice text={`${t("change.unread")} ${t(note.refusal)}`} />}
      {kept !== null && <Notice text={t("change.lost")} />}
      {kept !== null && dropsOwnOwner(kept, self) && <Notice text={t("change.lost_self")} />}
      {refusal !== null && <Notice text={t(refusal)} />}
      {stage.kind === "asking" || (stage.kind === "sending" && stage.asked) ? (
        <>
          <View ref={question} tabIndex={-1}>
            <Text role="alert">
              {questionOf(t, (items) => intl.formatList(items), stage.change, self)}
            </Text>
          </View>
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            <PillButton
              label={t("change.cancel")}
              disabled={sending}
              onPress={() =>
                action === "revoke" ? onCancel() : setStage({ kind: "editing", note: null })
              }
            />
            <PillButton
              variant="primary"
              label={
                sending
                  ? busyLabel
                  : t(action === "revoke" ? "change.confirm_revoke" : "change.confirm_roles")
              }
              disabled={sending}
              onPress={() => void send(stage.change, true)}
            />
          </View>
        </>
      ) : (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          {stage.kind === "editing" && <PillButton label={t("change.cancel")} onPress={onCancel} />}
          <PillButton
            ref={button}
            variant="primary"
            label={
              sending
                ? busyLabel
                : t(
                    stage.kind === "checking"
                      ? "change.checking"
                      : kept !== null
                        ? "change.retry"
                        : "change.save",
                  )
            }
            disabled={busy}
            onPress={() => void (stage.kind === "lost" ? send(stage.change, false) : ask())}
          />
        </View>
      )}
    </View>
  );
}
