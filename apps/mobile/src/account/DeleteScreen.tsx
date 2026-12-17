import { IconButton, List, Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useEffect, useState } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { SessionState } from "../session/controller";

type SignedIn = Extract<SessionState, { status: "signed_in" }>;

/** What the deletion removes, in the order it happens. */
const GOES = [
  "deleteAccount.goesDevices",
  "deleteAccount.goesShown",
  "deleteAccount.goesData",
  "deleteAccount.goesMedia",
] as const;

/** What the hub keeps after a deletion, and for how long. */
const STAYS = [
  "deleteAccount.staysAccount",
  "deleteAccount.staysKeys",
  "deleteAccount.staysHandle",
  "deleteAccount.staysBackups",
] as const;

/**
 * What the person types to confirm: the account's handle, or, when the
 * profile did not load or there is none, the word the question names.
 * `null` while the profile loads.
 */
type Phrase = { readonly kind: "handle"; readonly handle: string } | { readonly kind: "word" };

/**
 * Deletes the account, after a question that says it cannot be undone and
 * asks the person to type their handle. The screen says what goes, what
 * stays and for how long, and offers the export first.
 *
 * It shows the session's problem only after it sent a deletion itself:
 * the session keeps the problem of its last action, which can be a
 * sign-out.
 */
export function DeleteScreen({ state, onDelete }: { state: SignedIn; onDelete: () => void }) {
  const intl = useIntl();
  const router = useRouter();
  const api = state.api;
  const [phrase, setPhrase] = useState<Phrase | null>(null);
  const [typed, setTyped] = useState("");
  const [sent, setSent] = useState(false);
  const { confirming, ask, cancel, trigger } = useConfirmation();

  useEffect(() => {
    let live = true;
    const word = () => {
      if (live) setPhrase({ kind: "word" });
    };
    api.readProfile().then((read) => {
      if (!live) return;
      setPhrase(
        read.ok && read.value !== null
          ? { kind: "handle", handle: read.value.handle }
          : { kind: "word" },
      );
    }, word);
    return () => {
      live = false;
    };
  }, [api]);

  const word = intl.formatMessage({ id: "deleteAccount.word" });
  const ready =
    phrase !== null &&
    typedMatches(typed, phrase.kind === "handle" ? phrase.handle : word, phrase.kind === "handle");
  const busy = state.busy !== null;
  const problem = sent ? state.problem : null;

  return (
    <ActionScreen
      testID="delete-account"
      actions={
        confirming ? (
          <Confirm
            question={intl.formatMessage({ id: "deleteAccount.confirm" })}
            confirmLabel={intl.formatMessage({
              id:
                state.busy === "delete" ? "deleteAccount.deleting" : "deleteAccount.confirmDelete",
            })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            // The gate disables the action until the phrase matches.
            onConfirm={() => {
              setSent(true);
              onDelete();
            }}
            onCancel={() => {
              setTyped("");
              cancel();
            }}
            busy={busy}
            gate={{
              ready,
              field: (
                <TextField
                  testID="delete-confirm-field"
                  label={
                    phrase?.kind === "handle"
                      ? intl.formatMessage(
                          { id: "deleteAccount.typeHandle" },
                          { handle: isolate(`@${phrase.handle}`) },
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
                  // "for good", does. The field keeps the focus, so the
                  // next Tab reaches that button.
                  blurOnSubmit={false}
                  disabled={busy || phrase === null}
                />
              ),
            }}
          />
        ) : (
          <PillButton
            ref={trigger}
            label={intl.formatMessage({ id: "deleteAccount.delete" })}
            onPress={ask}
            disabled={busy}
          />
        )
      }
    >
      <IconButton
        icon="back"
        label={intl.formatMessage({ id: "common.back" })}
        onPress={() => (router.canGoBack() ? router.back() : router.replace("/account"))}
      />
      <Panel gap="lg">
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "deleteAccount.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "deleteAccount.body" })}</Text>
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "deleteAccount.goesTitle" })}
        </Text>
        <List testID="delete-goes" items={GOES.map((id) => intl.formatMessage({ id }))} />
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "deleteAccount.staysTitle" })}
        </Text>
        <List testID="delete-stays" items={STAYS.map((id) => intl.formatMessage({ id }))} />
        <Text tone="muted">{intl.formatMessage({ id: "deleteAccount.key" })}</Text>
        {problem !== null && <ProblemNotice problem={problem} />}
        {problem !== null && (problem.kind === "unreachable" || problem.kind === "server") && (
          <Text role="alert">{intl.formatMessage({ id: "deleteAccount.unknown" })}</Text>
        )}
      </Panel>
      <Panel gap="md">
        <Text>{intl.formatMessage({ id: "deleteAccount.exportFirst" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: "account.export" })}
          onPress={() => router.push("/export-data")}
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
  let given = typed.trim().toLowerCase();
  if (handle && given.startsWith("@")) given = given.slice(1);
  return given !== "" && given === expected.toLowerCase();
}
