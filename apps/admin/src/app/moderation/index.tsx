import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { router } from "expo-router";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { type Pressable, View } from "react-native";
import { useDevice } from "../../device/DeviceProvider";
import { useText } from "../../i18n";
import { OpenComplaints } from "../../moderation/OpenComplaints";
import { useQueue } from "../../moderation/queue";
import { caseIdIn, caseRow } from "../../moderation/words";
import { Heading } from "../../screens/Heading";

/**
 * The queue: the open cases in the hub's order, which this screen keeps.
 * The sentence about the staff log stands once, above the rows, so it is
 * read before the first case opens and not repeated on every row. The open
 * complaints follow the queue, since each leads to a case as a row does.
 */
export default function Queue() {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const { step, announce } = useDevice();
  const { queue, reload, more, skipUrgent, takeLeft } = useQueue();
  const rows = useRef(new Map<string, ComponentRef<typeof Pressable>>());
  // Back from a case, focus goes to its row, after the heading took it.
  useEffect(() => {
    const left = takeLeft();
    if (left !== null) webElement(rows.current.get(left))?.focus();
  }, [takeLeft]);
  const state = useRef<ComponentRef<typeof View>>(null);
  // The rows change and the button can go, so focus moves to what the queue now holds.
  const skip = async () => {
    if (!(await skipUrgent()) || state.current === null) return;
    announce("moderation.skipped");
    webElement(state.current)?.focus();
  };
  return (
    <>
      <Heading>{t("moderation.title")}</Heading>
      <Text>{t("moderation.logged")}</Text>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          role="link"
          href="/moderation/orders"
          onPress={() => router.navigate("/moderation/orders")}
          label={t("orders.title")}
        />
      </View>
      {queue.kind !== "refused" && (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            label={t("moderation.reload")}
            onPress={reload}
            disabled={queue.kind === "loading"}
          />
        </View>
      )}
      {queue.kind === "loading" && <Text>{t("loading")}</Text>}
      {queue.kind === "refused" && (
        <Notice
          text={t(queue.refusal)}
          action={{ label: t("moderation.retry"), onPress: reload }}
        />
      )}
      {queue.kind === "ready" && (
        <View ref={state} tabIndex={-1} testID="queue-state">
          <Text>
            {queue.open === 0
              ? t("moderation.empty")
              : t("moderation.total", { open: queue.open, urgent: queue.urgent })}
          </Text>
          {queue.open > 0 && queue.cases.length === 0 && <Text>{t("moderation.part_empty")}</Text>}
        </View>
      )}
      {queue.kind === "ready" && queue.urgent > 0 && queue.urgent < queue.open && (
        <View style={{ alignItems: "flex-start" }}>
          {/* Never disabled: that would drop the focus, and a press during a read does nothing. */}
          <PillButton label={t("moderation.skip_urgent")} onPress={() => void skip()} />
          {queue.skipFailed !== null && <Notice text={t(queue.skipFailed)} />}
        </View>
      )}
      {queue.kind === "ready" && queue.cases.length > 0 && (
        <Panel>
          <View role="list" testID="cases" style={{ gap: theme.space.sm }}>
            {queue.cases.map((summary) => (
              <View key={summary.case_id} role="listitem" style={{ alignItems: "flex-start" }}>
                <PillButton
                  ref={(row) => {
                    if (row === null) rows.current.delete(summary.case_id);
                    else rows.current.set(summary.case_id, row);
                  }}
                  testID={`case-${summary.case_id}`}
                  role="link"
                  href={`/moderation/${summary.case_id}`}
                  onPress={() =>
                    router.navigate({
                      pathname: "/moderation/[caseId]",
                      params: { caseId: summary.case_id },
                    })
                  }
                  label={caseRow(intl, summary)}
                />
              </View>
            ))}
          </View>
        </Panel>
      )}
      {queue.kind === "ready" && queue.more !== "idle" && queue.more !== "loading" && (
        <Notice text={t(queue.more)} />
      )}
      {queue.kind === "ready" && queue.next !== null && (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            label={t("moderation.more")}
            onPress={more}
            disabled={queue.more === "loading"}
          />
        </View>
      )}
      {step.kind === "signed_in" && <OpenComplaints client={step.client} />}
      <FindCase />
    </>
  );
}

/** Opens a case by the reference a person quotes, also a decided one, which no list holds. The case's page says when there is none. */
function FindCase() {
  const t = useText();
  const theme = useTheme();
  const [text, setText] = useState("");
  const [invalid, setInvalid] = useState(false);
  const open = () => {
    const caseId = caseIdIn(text);
    setInvalid(caseId === null);
    if (caseId !== null) router.navigate({ pathname: "/moderation/[caseId]", params: { caseId } });
  };
  return (
    <View style={{ gap: theme.space.md }}>
      <Text variant="title" level={2}>
        {t("moderation.find")}
      </Text>
      <TextField
        label={t("moderation.reference")}
        hint={t("moderation.reference_hint")}
        {...(invalid && { error: t("moderation.reference_invalid") })}
        value={text}
        onChangeText={setText}
        autoCapitalize="none"
        autoCorrect={false}
        spellCheck={false}
        onSubmitEditing={open}
      />
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={t("moderation.find_open")} onPress={open} />
      </View>
    </View>
  );
}
