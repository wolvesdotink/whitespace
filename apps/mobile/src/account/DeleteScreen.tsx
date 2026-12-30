import type { KeyFrom } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { List, Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { LockNote } from "../passkeys/LockNote";
import { useOwnKey } from "../passkeys/useOwnKey";
import { useOneAtATime } from "../passkeys/useQuestion";
import { useLeave } from "../people/useLeave";
import type { SessionState } from "../session/controller";
import type { Problem } from "../session/problems";
import { say } from "../statements/DecisionsPage";
import { useHoldsKept } from "../stories/KeptStories";
import { ifDecides } from "../voice/decides";
import { readSuccession, SUCCESSION_RULES } from "./succession";

type SignedIn = Extract<SessionState, { status: "signed_in" }>;

/** What becomes of money that is on its way. */
const MONEY = [
  "deleteAccount.moneyBack",
  "deleteAccount.moneyOut",
  "deleteAccount.moneyMonthly",
] as const;

/** What stays after a deletion, and for how long: with others first, then at the hub. */
const STAYS = [
  "deleteAccount.staysTerms",
  "deleteAccount.staysMessages",
  "deleteAccount.staysAccount",
  "deleteAccount.staysKeys",
  "deleteAccount.staysHandle",
  "deleteAccount.staysBackups",
  "deleteAccount.staysKept",
] as const;

/**
 * What the person types to confirm: the account's handle, or, when the
 * profile did not load or there is none, the word the question names.
 * `null` while the profile loads.
 */
type Expected = { readonly kind: "handle"; readonly handle: string } | { readonly kind: "word" };

/**
 * Deletes the account, after a question that says it cannot be undone and
 * asks the person to type their handle. The screen says what goes, what
 * becomes of their money, what stays and for how long, which organisations and projects close or change
 * hands, and offers the export first. Only the key to the account can sign the
 * deletion. So a device that does not hold it, or whose account has a passkey
 * or a key file, asks for one of them or the 24 words instead of the handle. A device that signed in too
 * recently says from when it can delete the account, in place of the button.
 *
 * It shows the session's problem only after it sent a deletion itself:
 * the session keeps the problem of its last action, which can be a
 * sign-out.
 */
export function DeleteScreen({
  state,
  onDelete,
}: {
  state: SignedIn;
  onDelete: (from: KeyFrom | null) => Promise<void>;
}) {
  const intl = useIntl();
  const router = useRouter();
  const leave = useLeave("/account");
  const api = state.api;
  const [expected, setExpected] = useState<Expected | null>(null);
  // Until when this device is too new to delete the account.
  const [newUntil, setNewUntil] = useState<number | null>(null);
  const [succession, setSuccession] = useState(SUCCESSION_RULES);
  const [typed, setTyped] = useState("");
  const [sent, setSent] = useState(false);
  // Why the sheet gave no passkey. The rest is the session's.
  const [unopened, setUnopened] = useState<Problem | null>(null);
  // The question closes when another tab kept the account: from then on it
  // asks for the key.
  const { confirming, askAfter, further, cancel, close, trigger } = useConfirmation(
    state.phraseDue,
  );
  const holdsKept = useHoldsKept(api);
  const asks: MessageId[] = ["deleteAccount.confirm"];
  if (holdsKept) asks.push("account.confirmKept");
  if (further !== null) asks.push(further);
  const problem = unopened ?? (sent ? state.problem : null);
  const key = useOwnKey(api, { problem, busy: state.busy !== null, device: "alone" });
  const busy = state.busy !== null || key.isAsked;
  const once = useOneAtATime();
  const reset = () => {
    setTyped("");
    setSent(false);
    setUnopened(null);
    key.drop();
  };
  const go = async () => {
    setUnopened(null);
    const taken = await key.take(async (from) => {
      setSent(true);
      await onDelete(from);
      return { ok: true, value: null };
    });
    if (!taken.ok) setUnopened(taken.problem);
  };

  useEffect(() => {
    let live = true;
    const word = () => {
      if (live) setExpected({ kind: "word" });
    };
    api.readProfile().then((read) => {
      if (!live) return;
      setExpected(
        read.ok && read.value !== null
          ? { kind: "handle", handle: read.value.handle }
          : { kind: "word" },
      );
    }, word);
    // Without the list the hub still refuses a device that is too new.
    api.readDevices().then(
      (read) => {
        if (!live || !read.ok) return;
        setNewUntil(read.value.devices.find((device) => device.own)?.newUntil ?? null);
      },
      () => {},
    );
    readSuccession(api).then(
      (read) => live && setSuccession(read),
      () => {},
    );
    return () => {
      live = false;
    };
  }, [api]);

  const word = intl.formatMessage({ id: "deleteAccount.word" });
  const ready =
    expected !== null &&
    typedMatches(
      typed,
      expected.kind === "handle" ? expected.handle : word,
      expected.kind === "handle",
    );

  return (
    <ActionScreen
      testID="delete-account"
      back={leave}
      actions={
        newUntil !== null ? undefined : confirming ? (
          <Confirm
            question={asks.map((id) => intl.formatMessage({ id })).join(" ")}
            confirmLabel={intl.formatMessage({
              id:
                state.busy === "delete"
                  ? "deleteAccount.deleting"
                  : key.byPasskey
                    ? "deleteAccount.confirmPasskey"
                    : "deleteAccount.confirmDelete",
            })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => void once(go)}
            onCancel={() => {
              reset();
              cancel();
            }}
            busy={busy}
            refused={
              problem !== null &&
              !key.told && (
                <>
                  <ProblemNotice problem={problem} />
                  {(problem.kind === "unreachable" || problem.kind === "server") && (
                    <Text role="alert">{intl.formatMessage({ id: "deleteAccount.unknown" })}</Text>
                  )}
                </>
              )
            }
            {...(!key.byDevice
              ? key.confirm
              : {
                  gate: {
                    ready,
                    field: (
                      <TextField
                        testID="delete-confirm-field"
                        label={
                          expected?.kind === "handle"
                            ? intl.formatMessage(
                                { id: "deleteAccount.typeHandle" },
                                { handle: isolate(`@${expected.handle}`) },
                              )
                            : intl.formatMessage({ id: "deleteAccount.typeWord" }, { word })
                        }
                        value={typed}
                        onChangeText={setTyped}
                        autoCapitalize="none"
                        autoComplete="off"
                        autoCorrect={false}
                        spellCheck={false}
                        // Enter deletes nothing: only the button, which says
                        // "for good", does. The field keeps the focus.
                        blurOnSubmit={false}
                        disabled={busy || expected === null}
                      />
                    ),
                  },
                })}
          />
        ) : (
          <PillButton
            ref={trigger}
            label={intl.formatMessage({ id: "deleteAccount.delete" })}
            onPress={() => {
              reset();
              void askAfter(() => ifDecides(api, "deleteAccount.confirmDecides"));
            }}
            disabled={busy}
          />
        )
      }
    >
      <Panel gap="lg">
        <Text variant="headline" level={1}>
          {intl.formatMessage({ id: "deleteAccount.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "deleteAccount.body" })}</Text>
        {key.byDevice && <LockNote lock={api.screenLock} />}
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "deleteAccount.goesTitle" })}
        </Text>
        <List
          testID="delete-goes"
          // In the order it happens.
          items={[
            intl.formatMessage({ id: "deleteAccount.goesDevices" }),
            intl.formatMessage({ id: "deleteAccount.goesShown" }),
            intl.formatMessage({ id: "deleteAccount.goesData" }),
            ...succession.map((line) => say(intl, line)),
            intl.formatMessage({ id: "deleteAccount.goesMedia" }),
          ]}
        />
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "deleteAccount.moneyTitle" })}
        </Text>
        <List testID="delete-money" items={MONEY.map((id) => intl.formatMessage({ id }))} />
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "deleteAccount.staysTitle" })}
        </Text>
        <List testID="delete-stays" items={STAYS.map((id) => intl.formatMessage({ id }))} />
        {newUntil !== null ? (
          <Text>
            {intl.formatMessage(
              { id: "deleteAccount.tooNew" },
              { date: new Date(newUntil * 1000) },
            )}
          </Text>
        ) : key.isUnsure ? null : (
          <Text tone="muted">
            {intl.formatMessage({
              id: key.byDevice
                ? "deleteAccount.key"
                : state.phraseDue
                  ? "deleteAccount.held"
                  : key.byWords
                    ? "deleteAccount.phrase"
                    : "deleteAccount.passkey",
            })}
          </Text>
        )}
      </Panel>
      <Panel gap="md">
        <Text>{intl.formatMessage({ id: "deleteAccount.exportFirst" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: "account.export" })}
          onPress={() => {
            // This screen stays under the next one: no words stay in it.
            reset();
            close();
            router.push("/export-data");
          }}
          disabled={busy}
        />
      </Panel>
    </ActionScreen>
  );
}

/**
 * Whether `typed` names `expected`: spaces at either end and case do not
 * count, and a handle may start with `@`.
 */
export function typedMatches(typed: string, expected: string, handle: boolean): boolean {
  let given = typed.trim().normalize("NFC").toLowerCase();
  if (handle && given.startsWith("@")) given = given.slice(1);
  return given !== "" && given === expected.normalize("NFC").toLowerCase();
}
