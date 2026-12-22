import type { MessageId } from "@whitespace/i18n";
import { IconButton, Panel, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { Choices } from "../components/Choices";
import { type FocusTarget, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { useLinkTo } from "../navigation/useLinkTo";
import type { AccountApi, Readers } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";

const CHOICES: readonly { readers: Readers; label: MessageId; holds: MessageId }[] = [
  { readers: "everybody", label: "readers.everybody", holds: "readers.nowEverybody" },
  { readers: "signed_in", label: "readers.signedIn", holds: "readers.nowSignedIn" },
];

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

/**
 * Shows and changes who can see what the account publishes. A press saves
 * at once. The screen shows only what the hub said it holds: after a save
 * without an answer it asks, and until it knows, neither choice is on. One
 * request runs at a time: two saves could reach the hub in another order
 * than their answers come back.
 */
export function ReadersScreen({ api }: { api: AccountApi }) {
  const intl = useIntl();
  const router = useRouter();
  const [held, setHeld] = useState<Readers | null>(null);
  const [running, setRunning] = useState<"read" | "save" | null>("read");
  const [failed, setFailed] = useState<{ problem: Problem; wanted: Readers | null } | null>(null);
  const [limits, setLimits] = useState(false);
  const first = useRef<FocusTarget>(null);
  // The request that runs. An answer to any other one changes nothing.
  const request = useRef<object | null>(null);
  const run = useCallback(
    async (wanted: Readers | null) => {
      if (request.current !== null) return;
      const own = {};
      request.current = own;
      setRunning(wanted === null ? "read" : "save");
      setFailed(null);
      const asked = await (wanted === null ? api.readReaders() : api.setReaders(wanted));
      const answer = asked.ok || wanted === null ? asked : await api.readReaders();
      if (request.current !== own) return;
      request.current = null;
      const now = answer.ok ? answer.value : null;
      setHeld(now);
      setRunning(null);
      if (!asked.ok && (now === null || now !== wanted)) {
        setFailed({ problem: asked.problem, wanted });
      } else if (wanted !== null) {
        storesFor(api).announcer.say(
          now === "signed_in" ? "readers.nowSignedIn" : "readers.nowEverybody",
        );
      }
    },
    [api],
  );
  useEffect(() => {
    void run(null);
    return () => {
      request.current = null;
    };
  }, [run]);
  const holds = CHOICES.find(({ readers }) => readers === held)?.holds;
  return (
    <ActionScreen testID="who-can-see">
      <IconButton
        icon="back"
        label={intl.formatMessage({ id: "common.back" })}
        onPress={() => (router.canGoBack() ? router.back() : router.replace("/account"))}
      />
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "readers.title" })}
      </Text>
      <Panel gap="lg">
        <Text>{intl.formatMessage({ id: "readers.covers" })}</Text>
        <Choices
          question={intl.formatMessage({ id: "readers.question" })}
          testID="readers"
          description={[
            intl.formatMessage({ id: "readers.closes" }),
            intl.formatMessage({ id: "readers.accountsStill" }),
          ]}
        >
          {CHOICES.map(({ readers, label }, index) => (
            // Never disabled: a browser drops the focus of a disabled button.
            <PillButton
              key={readers}
              {...(index === 0 && { ref: first })}
              label={intl.formatMessage({ id: label })}
              variant={held === readers ? "primary" : "outline"}
              active={held === readers}
              onPress={() => {
                if (held !== readers) void run(readers);
              }}
            />
          ))}
        </Choices>
        {running !== null ? (
          <Text tone="muted" aria-live="polite">
            {intl.formatMessage({ id: running === "read" ? "readers.reading" : "readers.saving" })}
          </Text>
        ) : (
          holds !== undefined && (
            <Text testID="readers-now">{intl.formatMessage({ id: holds })}</Text>
          )
        )}
        {failed !== null && (
          <ProblemNotice
            problem={failed.problem}
            action={{
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void run(failed.wanted).then(() => refocus(first.current)),
            }}
          />
        )}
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
