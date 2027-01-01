import type { MessageId } from "@whitespace/i18n";
import { PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { Choices } from "./Choices";
import { type FocusTarget, refocus } from "./focus";
import { ProblemNotice } from "./ProblemNotice";

/** A setting of the account that the hub holds as one of a few values. */
export type HeldSetting<T extends string> = {
  /** Each value with its button and the sentence that says it holds. */
  readonly choices: readonly { value: T; label: MessageId; holds: MessageId }[];
  readonly read: (api: AccountApi) => Promise<Outcome<T>>;
  /** Answers what the hub holds now. */
  readonly save: (api: AccountApi, wanted: T) => Promise<Outcome<T>>;
};

/** A request that runs, for a read without `wanted`, and the choice pressed since. */
type Running<T> = { readonly wanted: T | null; next: T | null };

/**
 * Shows and changes `setting`, which stays the same object. A press saves
 * at once. The buttons show only what the hub said it holds: after a save
 * without an answer they ask, and until they know, no choice is on. One
 * request runs at a time: two saves could reach the hub in another order
 * than their answers come back. So a press while the buttons ask waits for
 * the answer, and is saved then if the hub holds another one.
 */
export function HeldChoice<T extends string>({
  api,
  setting,
  question,
  description,
  testID,
}: {
  api: AccountApi;
  setting: HeldSetting<T>;
  question: MessageId;
  description: readonly MessageId[];
  testID: string;
}) {
  const intl = useIntl();
  const { choices } = setting;
  const [held, setHeld] = useState<T | null>(null);
  const [running, setRunning] = useState<"read" | "save" | null>("read");
  const [failed, setFailed] = useState<{ problem: Problem; wanted: T | null } | null>(null);
  const first = useRef<FocusTarget>(null);
  // The request that runs. An answer to any other one changes nothing.
  const request = useRef<Running<T> | null>(null);
  const run = useCallback(
    async (wanted: T | null) => {
      if (request.current !== null) {
        if (wanted !== null && request.current.wanted === null) request.current.next = wanted;
        return;
      }
      const own: Running<T> = { wanted, next: null };
      request.current = own;
      setRunning(wanted === null ? "read" : "save");
      setFailed(null);
      const asked = await (wanted === null ? setting.read(api) : setting.save(api, wanted));
      const answer = asked.ok || wanted === null ? asked : await setting.read(api);
      if (request.current !== own) return;
      request.current = null;
      const now = answer.ok ? answer.value : null;
      setHeld(now);
      if (own.next !== null && own.next !== now) return run(own.next);
      setRunning(null);
      if (!asked.ok && (now === null || now !== wanted)) {
        setFailed({ problem: asked.problem, wanted });
      } else if (wanted !== null || own.next !== null) {
        const said = setting.choices.find(({ value }) => value === now);
        if (said !== undefined) storesFor(api).announcer.say(said.holds);
      }
    },
    [api, setting],
  );
  useEffect(() => {
    void run(null);
    return () => {
      request.current = null;
    };
  }, [run]);
  const holds = choices.find(({ value }) => value === held)?.holds;
  return (
    <>
      <Choices
        question={intl.formatMessage({ id: question })}
        testID={testID}
        description={description.map((id) => intl.formatMessage({ id }))}
      >
        {choices.map(({ value, label }, index) => (
          // Never disabled: a browser drops the focus of a disabled button.
          <PillButton
            key={value}
            {...(index === 0 && { ref: first })}
            label={intl.formatMessage({ id: label })}
            variant={held === value ? "primary" : "soft"}
            active={held === value}
            onPress={() => {
              if (held !== value) void run(value);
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
          <Text testID={`${testID}-now`}>{intl.formatMessage({ id: holds })}</Text>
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
    </>
  );
}
