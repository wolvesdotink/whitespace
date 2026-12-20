// The form an owner enrols a staff member with. The key typed and the roles
// chosen live in this component's state only: the Staff section mounts a
// fresh form after each enrolment, and leaving the section drops it, so the
// key reaches no storage, address or cache.

import type { StaffClient, StaffRole } from "@whitespace/crypto";
import {
  Checkbox,
  Notice,
  Panel,
  PillButton,
  Text,
  TextField,
  useTheme,
  webElement,
} from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { useText } from "../i18n";
import {
  bodyOf,
  type Draft,
  EMPTY_DRAFT,
  type Field,
  type FieldError,
  type NewMember,
  questionOf,
  ROLES,
  sentOf,
} from "./enrol";
import type { Refusal } from "./refusal";

/**
 * Where the enrolment stands. `lost` keeps the body sent without an
 * answer: the hub may have enrolled the key, and it answers a current key
 * enrolled again with its member, so the fields stay as sent and "Try
 * again" sends that body.
 */
type Stage =
  | { readonly kind: "editing"; readonly refusal: Refusal | null }
  | { readonly kind: "asking"; readonly body: NewMember }
  | { readonly kind: "sending"; readonly body: NewMember; readonly asked: boolean }
  | { readonly kind: "lost"; readonly body: NewMember; readonly refusal: Refusal | null };

export function EnrolForm({
  client,
  onEnrolled,
}: {
  client: StaffClient;
  /** The hub's staff id for the key, with the roles sent. */
  onEnrolled: (staff: string, roles: readonly StaffRole[]) => void;
}) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const [errors, setErrors] = useState<Partial<Record<Field, FieldError>>>({});
  const [stage, setStage] = useState<Stage>({ kind: "editing", refusal: null });
  const question = useRef<ComponentRef<typeof View>>(null);
  const button = useRef<ComponentRef<typeof Pressable>>(null);
  // Set when the button that enrols is to take focus once it shows again.
  const toButton = useRef(false);
  const abort = useRef(new AbortController());
  useEffect(() => () => abort.current.abort(), []);
  useEffect(() => {
    if (stage.kind === "asking") webElement(question.current)?.focus();
    else if (toButton.current) webElement(button.current)?.focus();
    toButton.current = false;
  }, [stage]);

  const change = (next: Partial<Draft>, field: Field) => {
    setDraft({ ...draft, ...next });
    setErrors({ ...errors, [field]: undefined });
    if (stage.kind === "editing" && stage.refusal !== null)
      setStage({ kind: "editing", refusal: null });
  };
  const ask = () => {
    const checked = bodyOf(draft);
    if (!checked.ok) return setErrors(checked.errors);
    setErrors({});
    setStage({ kind: "asking", body: checked.body });
  };
  const send = async (body: NewMember, asked: boolean) => {
    setStage({ kind: "sending", body, asked });
    const answer = await client.enrol(body.key, body.roles, abort.current.signal);
    if (abort.current.signal.aborted) return;
    if (answer.ok) return onEnrolled(answer.data.staff, body.roles);
    const sent = sentOf(answer.error);
    toButton.current = true;
    switch (sent.kind) {
      case "lost":
        return setStage({ kind: "lost", body, refusal: null });
      case "field":
        setErrors({ key: sent.error });
        return setStage({ kind: "editing", refusal: null });
      case "refused":
        // A retry after a lost answer keeps the body: the first try may stand.
        return setStage(
          asked
            ? { kind: "editing", refusal: sent.refusal }
            : { kind: "lost", body, refusal: sent.refusal },
        );
    }
  };

  const kept = stage.kind === "lost" || (stage.kind === "sending" && !stage.asked);
  const locked = stage.kind !== "editing";
  const toggle = (role: StaffRole, on: boolean) =>
    change(
      { roles: on ? [...draft.roles, role] : draft.roles.filter((held) => held !== role) },
      "roles",
    );
  return (
    <>
      <Text variant="title" level={2}>
        {t("enrol.title")}
      </Text>
      <Panel>
        <View style={{ gap: theme.space.lg }}>
          <TextField
            label={t("enrol.key")}
            hint={t("enrol.key_hint")}
            {...(errors.key !== undefined && { error: t(errors.key) })}
            value={draft.key}
            onChangeText={(key) => change({ key }, "key")}
            autoCapitalize="none"
            autoCorrect={false}
            spellCheck={false}
            multiline
            disabled={locked}
          />
          <View role="group" aria-label={t("enrol.roles")} style={{ gap: theme.space.xs }}>
            <Text variant="label">{t("enrol.roles")}</Text>
            {ROLES.map((role) => (
              <View key={role}>
                <Checkbox
                  label={t(`role.${role}`)}
                  checked={draft.roles.includes(role)}
                  onChange={(on) => toggle(role, on)}
                  disabled={locked}
                />
                <Text variant="caption">{t(`role_does.${role}`)}</Text>
              </View>
            ))}
            {errors.roles !== undefined && (
              <Text variant="caption" role="alert">
                {t(errors.roles)}
              </Text>
            )}
          </View>
          {kept && <Notice text={t("enrol.lost")} />}
          {(stage.kind === "editing" || stage.kind === "lost") && stage.refusal !== null && (
            <Notice text={t(stage.refusal)} />
          )}
          {stage.kind === "asking" || (stage.kind === "sending" && stage.asked) ? (
            <View style={{ gap: theme.space.md }}>
              <View ref={question} tabIndex={-1}>
                <Text role="alert">
                  {questionOf(t, (items) => intl.formatList(items), stage.body)}
                </Text>
              </View>
              <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
                <PillButton
                  label={t("enrol.cancel")}
                  disabled={stage.kind === "sending"}
                  onPress={() => {
                    toButton.current = true;
                    setStage({ kind: "editing", refusal: null });
                  }}
                />
                <PillButton
                  variant="primary"
                  label={t(stage.kind === "sending" ? "enrol.sending" : "enrol.confirm")}
                  disabled={stage.kind === "sending"}
                  onPress={() => void send(stage.body, true)}
                />
              </View>
            </View>
          ) : (
            <View style={{ alignItems: "flex-start" }}>
              <PillButton
                ref={button}
                variant="primary"
                label={t(
                  stage.kind === "sending"
                    ? "enrol.sending"
                    : kept
                      ? "enrol.retry"
                      : "enrol.submit",
                )}
                disabled={stage.kind === "sending"}
                onPress={() => (stage.kind === "lost" ? void send(stage.body, false) : ask())}
              />
            </View>
          )}
        </View>
      </Panel>
    </>
  );
}
