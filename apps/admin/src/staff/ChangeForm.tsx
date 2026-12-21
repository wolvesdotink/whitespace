// The form under a member's row that changes their roles, revokes them,
// adds a key to them or revokes one of their keys. What the owner chooses
// and types lives in this component's state only, and goes
// with it: the Staff section mounts it for one row at a time, and nothing
// of it reaches storage, the address or a cache.

import type { ApiError, components } from "@whitespace/api-client";
import { loadCrypto, type StaffClient, type StaffRole } from "@whitespace/crypto";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { Notice, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import {
  type Action,
  type Change,
  type ChangeRefusal,
  type Checked,
  checkedOf,
  currentKeys,
  dropsOwnOwner,
  type KeyToRevoke,
  questionOf,
  rolesChange,
  sentOf,
  unavailableOf,
} from "./change";
import { parseStaffKey } from "./enrol";
import { RoleChoice } from "./RoleChoice";
import { readsMeAgain } from "./refusal";

type Member = components["schemas"]["Member"];

/**
 * How a change form ends: the change stood, `held` when the hub answered a
 * key added with a key the member held already; or a refusal said the list
 * is out of date.
 */
export type ChangeResult =
  | { readonly change: Change; readonly held: boolean }
  | { readonly stale: ChangeRefusal };

/** The sentence at the field of a key added. */
type KeyError = AdminMessageId &
  ("enrol.error.key" | "keys.error.revoked" | "keys.error.other_member" | "keys.error.unavailable");

/** Sends `change` once; `held` as for `ChangeResult`, from the row's keys. */
async function request(
  client: StaffClient,
  member: Member,
  change: Change,
  signal: AbortSignal,
): Promise<
  { readonly ok: true; readonly held: boolean } | { readonly ok: false; readonly error: ApiError }
> {
  switch (change.kind) {
    case "add_key": {
      const answer = await client.addKey(change.staff, change.key, signal);
      if (!answer.ok) return answer;
      const id = answer.data.key_id;
      return { ok: true, held: currentKeys(member).some((key) => key.key_id === id) };
    }
    case "revoke_key":
    case "revoke":
    case "roles": {
      const answer = await (change.kind === "revoke_key"
        ? client.revokeKey(change.keyId, signal)
        : change.kind === "revoke"
          ? client.revokeMember(change.staff, signal)
          : client.setRoles(change.staff, change.roles, signal));
      return answer.ok ? { ok: true, held: false } : answer;
    }
  }
}

/** The labels of the button that sends each action: before the question, in it, and while out. */
const BUTTONS = {
  roles: ["change.save", "change.confirm_roles", "change.saving"],
  revoke: ["change.save", "change.confirm_revoke", "change.revoking"],
  add_key: ["keys.submit", "keys.confirm_add", "keys.adding"],
  revoke_key: ["keys.revoke", "keys.confirm_revoke", "keys.revoking"],
} as const satisfies Record<Action["kind"], readonly AdminMessageId[]>;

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
  ownKeyId,
  onCancel,
  onDone,
}: {
  client: StaffClient;
  member: Member;
  action: Action;
  /** Whether the member is the owner using this device. */
  self: boolean;
  /** The key id this device signs with. */
  ownKeyId: string;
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
  const [keyText, setKeyText] = useState("");
  const [keyError, setKeyError] = useState<KeyError | null>(null);
  // The list read before the question, which tells why the hub refused a key added.
  const read = useRef<readonly Member[]>([]);
  const [stage, setStage] = useState<Stage>(() => {
    // A revocation of a member needs no read first: it sets nothing a list
    // out of date could get wrong. A key's revocation reads the member at
    // once, since its question says whether the key is their last.
    switch (action.kind) {
      case "revoke":
        return { kind: "asking", change: { kind: "revoke", staff: member.staff }, refusal: null };
      case "revoke_key":
        return { kind: "checking" };
      case "roles":
      case "add_key":
        return { kind: "editing", note: null };
    }
  });
  const asksFirst = action.kind === "revoke" || action.kind === "revoke_key";
  const box = useRef<ComponentRef<typeof View>>(null);
  const question = useRef<ComponentRef<typeof View>>(null);
  const opened = useRef(false);
  const button = useRef<ComponentRef<typeof Pressable>>(null);
  const abort = useRef(new AbortController());
  useEffect(() => () => abort.current.abort(), []);
  // biome-ignore lint/correctness/useExhaustiveDependencies: the read runs once, as the form opens.
  useEffect(() => {
    if (action.kind === "revoke_key") void ask();
  }, []);
  useEffect(() => {
    // The question takes focus when it is asked, and again after a refusal;
    // the form when it opens without one; the button that sends when the
    // form comes back to it.
    if (stage.kind === "asking") webElement(question.current)?.focus();
    else if (!opened.current) webElement(box.current)?.focus();
    else if (stage.kind !== "sending") webElement(button.current)?.focus();
    opened.current = true;
  }, [stage.kind]);

  const send = async (change: Change, asked: boolean) => {
    setStage({ kind: "sending", change, asked });
    const { signal } = abort.current;
    const answer = await request(client, member, change, signal);
    if (signal.aborted) return;
    if (answer.ok) return onDone({ change, held: answer.held });
    const sent = sentOf(answer.error, change);
    switch (sent.kind) {
      case "lost":
        return setStage({ kind: "lost", change, refusal: null });
      case "stale":
        return onDone({ stale: sent.refusal });
      case "key":
        if (change.kind === "add_key") {
          const crypto = await loadCrypto();
          if (signal.aborted) return;
          setKeyError(
            sent.error ??
              unavailableOf(read.current, change.staff, crypto.staffKeyIdText(change.key)),
          );
        }
        return setStage({ kind: "editing", note: null });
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
    let change: Change | KeyToRevoke | null;
    if (action.kind === "add_key") {
      const key = parseStaffKey(keyText);
      if (key === null) return setKeyError("enrol.error.key");
      change = { kind: "add_key", staff: member.staff, key, roles: base };
    } else if (action.kind === "revoke_key") {
      const { keyId } = action;
      change = { kind: "revoke_key", staff: member.staff, keyId, own: keyId === ownKeyId };
    } else {
      change = rolesChange(member.staff, base, chosen);
      if (change === null) return setStage({ kind: "editing", note: { kind: "nothing" } });
    }
    setStage({ kind: "checking" });
    const { signal } = abort.current;
    const answer = await client.members(signal);
    if (signal.aborted) return;
    if (answer.ok) read.current = answer.data.members;
    const checked = checkedOf(answer.ok ? answer.data.members : answer.error, base, change);
    switch (checked.kind) {
      case "ask":
        return setStage({ kind: "asking", change: checked.change, refusal: null });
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
  const [submitLabel, confirmLabel, busyLabel] = BUTTONS[action.kind];
  return (
    <View ref={box} tabIndex={-1} style={{ gap: theme.space.md }}>
      {action.kind === "add_key" && (
        <TextField
          label={t("keys.field", { staff: member.staff })}
          hint={t("keys.field_hint")}
          {...(keyError !== null && { error: t(keyError) })}
          value={keyText}
          onChangeText={(text) => {
            setKeyText(text);
            setKeyError(null);
          }}
          autoCapitalize="none"
          autoCorrect={false}
          spellCheck={false}
          multiline
          disabled={stage.kind !== "editing"}
        />
      )}
      {action.kind === "roles" && (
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
            <Text role="alert">{questionOf(t, intl, stage.change, self)}</Text>
          </View>
          <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
            <PillButton
              label={t("change.cancel")}
              disabled={sending}
              onPress={() => (asksFirst ? onCancel() : setStage({ kind: "editing", note: null }))}
            />
            <PillButton
              variant="primary"
              label={t(sending ? busyLabel : confirmLabel)}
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
            label={t(
              sending
                ? busyLabel
                : stage.kind === "checking"
                  ? "change.checking"
                  : kept !== null
                    ? "change.retry"
                    : submitLabel,
            )}
            disabled={busy}
            onPress={() => void (stage.kind === "lost" ? send(stage.change, false) : ask())}
          />
        </View>
      )}
    </View>
  );
}
