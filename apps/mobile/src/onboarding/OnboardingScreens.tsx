import type { MessageId } from "@whitespace/i18n";
import { Icon, Panel, PillButton, Text, TextField, TextLink } from "@whitespace/ui";
import { useLocalSearchParams, useRouter } from "expo-router";
import { type ReactNode, useContext, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { COSTS_PATH } from "../costs/routes";
import { EmailStep } from "../email/EmailStep";
import { LegalLinks } from "../legal/LegalLinks";
import { type LegalDocument, legalHref, MINIMUM_AGE } from "../legal/routes";
import { type LegalState, type LegalText, useLegalText } from "../legal/useLegalText";
import { useLinkTo } from "../navigation/useLinkTo";
import { PageNeedsAccount } from "../navigation/wanted";
import { ProfileForm } from "../profile/ProfileForm";
import { RECORDINGS_OFFERED } from "../recordings/offered";
import type { AccountApi, Outcome, SessionController, SessionState } from "../session/controller";
import { messageOf, type Problem } from "../session/problems";
import type { Ended, GoneReason } from "../session/progress";
import type { ScreenLock } from "../session/screenLock";
import { Confirm, useConfirmation } from "./Confirm";
import { KeepAccount } from "./KeepAccount";
import { KeepPhrase } from "./KeepPhrase";
import { signInWithPasskey } from "./signInWithPasskey";
import { useSignUp } from "./useSignUp";

type Actions = SessionController;

/** The onboarding screen for the session's state. */
export function Onboarding({ state, actions }: { state: SessionState; actions: Actions }) {
  // The button that saved the profile said that the passkey comes next.
  const [named, setNamed] = useState(false);
  /** The record of the account whose passkey was made here a moment ago, before any reload. */
  const [made, setMade] = useState<string | null>(null);
  switch (state.status) {
    case "store_failed":
      return (
        <StoreFailed
          busy={state.busy}
          problem={state.problem}
          onRetry={() => void actions.retry()}
        />
      );
    case "none":
      return (
        <Welcome
          busy={state.busy}
          {...(state.ended !== undefined && { ended: state.ended })}
          problem={state.problem}
          onCreate={(terms, invitation) => void actions.create(terms, invitation)}
          {...(actions.hasPasskeys() && { onSignIn: () => void signInWithPasskey(actions) })}
        />
      );
    case "pending":
      return (
        <Pending
          busy={state.busy}
          attempts={state.attempts}
          signIn={state.signIn}
          problem={state.problem}
          onResume={() => void actions.resume()}
          onDiscard={() => void actions.discardPending()}
        />
      );
    case "damaged":
      return (
        <Damaged
          reason={state.reason}
          busy={state.busy}
          problem={state.problem}
          onRemove={() => void actions.removeDamaged()}
        />
      );
    case "signed_in":
      if (state.step === "address") {
        return (
          <EmailStep
            key={state.record}
            api={state.api}
            afterPasskey={made === state.record}
            onDone={() => actions.finishOnboarding()}
          />
        );
      }
      return state.step === "recovery" ? (
        <KeepAccount
          key={state.record}
          actions={actions}
          storageKept={state.storageKept}
          pressed={named}
          askLater
          onLater={() => actions.putPhraseOff()}
          onDone={() => setMade(state.record)}
        />
      ) : (
        // Keyed by the account, so the answer for one account never shows
        // the form to the next.
        <ProfileSetup
          key={state.record}
          api={state.api}
          passkeyNext={actions.passkeySetup() !== null}
          onDone={(saved) => {
            setNamed(saved);
            actions.finishOnboarding();
          }}
        />
      );
    case "signed_out":
      return (
        <SignedOut
          key={state.record}
          gone={state.gone}
          busy={state.busy}
          problem={state.problem}
          lock={actions.screenLock()}
          read={() => actions.readPhrase()}
          onKept={() => actions.forgetPhrase()}
          onRemove={() => void actions.removeSignedOut()}
        />
      );
    default:
      return null;
  }
}

/** What the welcome screen says about the account this device just left. */
function endedMessage(ended: Ended): MessageId {
  switch (ended) {
    case "signed_out":
      return "welcome.signedOut";
    case "account_deleted":
    case "deletion_accepted":
      return "welcome.deleted";
    case "unknown_account":
      return "welcome.gone";
  }
}

/**
 * The start, with the one act that makes an account. It reads the terms
 * first and offers that act only once it holds them, or knows that this
 * server publishes none: nobody accepts a text that could not be read. Where
 * the hub asks for an invitation, it asks for the code first, and where
 * nobody can have a new account, it does not offer the act. The code of an
 * invitation link stands after the `#`, so a reload keeps it.
 */
export function Welcome({
  busy,
  ended,
  problem,
  onCreate,
  onSignIn,
}: {
  busy: boolean;
  /** How the account that was here until now left this device. */
  ended?: Ended;
  problem: Problem | null;
  /**
   * Gets the terms the person accepted, or nothing on a server that
   * publishes none, and the invitation code if there is one to send.
   */
  onCreate: (terms?: LegalText, invitation?: string) => void;
  /**
   * Signs in with a passkey, where this device can use one. A browser opens its
   * sheet only in the press itself. On a phone the page of the sign-in opens
   * first and then asks: Android draws no other page while its question is
   * open, and this one has nothing for who has no passkey.
   */
  onSignIn?: () => void;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const inPress = Platform.OS === "web";
  const signIn = linkTo(
    onSignIn === undefined || inPress
      ? "/sign-in"
      : { pathname: "/sign-in", params: { pressed: "1" } },
  );
  const pageNeedsAccount = useContext(PageNeedsAccount);
  const { state: terms, retry } = useLegalText("terms");
  const hub = useSignUp(terms.kind !== "error");
  const read = typeof hub === "object" ? hub.sign_up : hub;
  const link = useLocalSearchParams<{ "#"?: string }>();
  const [code, setCode] = useState(link["#"] ?? "");
  const refused = problem?.kind === "invitation" ? problem : null;
  // A refusal is newer than what the screen read.
  const closed = read === "nobody" || problem?.kind === "sign_up_closed";
  // Once a refusal asked for the code, the field stays for the next try.
  const [asked, setAsked] = useState(false);
  if (refused !== null && !asked) setAsked(true);
  const invited = !closed && (read === "invited" || asked);
  // A link's code goes along also when the screen could not read the setting.
  const sent = invited || (read === "unread" && code !== "") ? code : undefined;
  // The hub refused the terms this screen holds. Each refusal is a new problem.
  useEffect(() => {
    if (problem?.kind === "terms_changed") retry();
  }, [problem, retry]);
  const failed = terms.kind === "error";
  const label = busy ? "welcome.creating" : failed ? "common.tryAgain" : "welcome.create";
  return (
    <ActionScreen
      testID="welcome"
      actions={
        <>
          <PillButton
            label={intl.formatMessage({ id: "welcome.signIn" })}
            {...signIn}
            onPress={() => {
              if (inPress) onSignIn?.();
              signIn.onPress();
            }}
            disabled={busy}
          />
          {!closed && <Agreement terms={terms} />}
          {!closed && terms.kind !== "loading" && (failed || read !== undefined) && (
            <PillButton
              variant="primary"
              label={intl.formatMessage({ id: label })}
              onPress={
                failed
                  ? retry
                  : () => onCreate(terms.kind === "ready" ? terms.text : undefined, sent)
              }
              disabled={busy || (invited && !failed && code.trim() === "")}
            />
          )}
        </>
      }
    >
      <Panel gap="lg">
        <Text variant="display" role="heading">
          {intl.formatMessage({ id: "welcome.title" })}
        </Text>
        {ended !== undefined && (
          <Text testID="welcome-ended">{intl.formatMessage({ id: endedMessage(ended) })}</Text>
        )}
        {pageNeedsAccount !== null && (
          <Text>{intl.formatMessage({ id: pageNeedsAccount.say })}</Text>
        )}
        {pageNeedsAccount?.report && (
          <View style={{ alignItems: "flex-start" }}>
            <PillButton
              label={intl.formatMessage({ id: "visitor.report" })}
              {...linkTo(pageNeedsAccount.report)}
            />
          </View>
        )}
        <Text>
          {intl.formatMessage({
            id: RECORDINGS_OFFERED ? "welcome.bodyRecordings" : "welcome.body",
          })}
        </Text>
        <Text tone="muted">{intl.formatMessage({ id: "welcome.keys" })}</Text>
        {closed && <Text>{intl.formatMessage({ id: "welcome.closed" })}</Text>}
        {invited && (
          <TextField
            label={intl.formatMessage({ id: "welcome.invitation" })}
            hint={intl.formatMessage({ id: "welcome.invited" })}
            value={code}
            onChangeText={setCode}
            {...(refused && { error: intl.formatMessage({ id: messageOf(refused).id }) })}
            autoCapitalize="characters"
            autoCorrect={false}
            spellCheck={false}
            disabled={busy}
          />
        )}
        {problem !== null && refused === null && !closed && <ProblemNotice problem={problem} />}
      </Panel>
      <LegalLinks />
      <View style={{ flexDirection: "row" }}>
        <PillButton label={intl.formatMessage({ id: "costs.link" })} {...linkTo(COSTS_PATH)} />
      </View>
    </ActionScreen>
  );
}

/** What creating an account means: the age, and the terms this server publishes. */
function Agreement({ terms }: { terms: LegalState }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const linkOf = (document: LegalDocument) => (words: ReactNode[]) => (
    <TextLink key={document} {...linkTo(legalHref(document))}>
      {words.join("")}
    </TextLink>
  );
  switch (terms.kind) {
    case "loading":
      return <Text aria-live="polite">{intl.formatMessage({ id: "welcome.readingTerms" })}</Text>;
    case "error":
      return <ProblemNotice problem={terms.problem} />;
    case "none":
      return (
        <Text>{intl.formatMessage({ id: "welcome.agreeNoTerms" }, { age: MINIMUM_AGE })}</Text>
      );
    case "ready":
      return (
        <>
          <Text>
            {intl.formatMessage(
              { id: "welcome.agree" },
              { age: MINIMUM_AGE, terms: linkOf("terms"), privacy: linkOf("privacy") },
            )}
          </Text>
          {!intl.locale.startsWith(terms.text.language) && (
            <Text>
              {intl.formatMessage({ id: "welcome.termsOnlyIn" }, { language: terms.text.language })}
            </Text>
          )}
        </>
      );
  }
}

export function Pending({
  busy,
  attempts,
  signIn,
  problem,
  onResume,
  onDiscard,
}: {
  busy: boolean;
  attempts: number;
  /** Whether it is a sign-in with the recovery phrase and not a creation: nothing is lost with it. */
  signIn: boolean;
  problem: Problem | null;
  onResume: () => void;
  onDiscard: () => void;
}) {
  const intl = useIntl();
  // A resume in another tab changes `attempts`, and with it what starting
  // over means: the question closes, and the person asks again.
  const { confirming, ask, cancel, trigger } = useConfirmation(attempts);
  // The hub refused the creation for good: trying again would get the same
  // answer, so only starting over is offered.
  const refused =
    !busy &&
    (problem?.kind === "creation_refused" ||
      (problem?.kind === "sign_in" && problem.why === "refused"));
  const say = signIn
    ? ({
        title: "pending.signInTitle",
        busyTitle: "pending.signInBusyTitle",
        refusedTitle: "pending.signInRefusedTitle",
        body: "pending.signInBody",
        confirm: "pending.signInConfirm",
      } as const)
    : ({
        title: "pending.title",
        busyTitle: "pending.busyTitle",
        refusedTitle: "pending.refusedTitle",
        body: attempts > 0 ? "pending.bodySent" : "pending.bodyNotSent",
        confirm: attempts > 0 ? "pending.confirmSent" : "pending.confirmNotSent",
      } as const);
  return (
    <ActionScreen
      testID="pending"
      actions={
        confirming ? (
          <Confirm
            question={intl.formatMessage({
              id: say.confirm,
            })}
            confirmLabel={intl.formatMessage({ id: "pending.confirmDiscard" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={onDiscard}
            onCancel={cancel}
            busy={busy}
          />
        ) : (
          <>
            <PillButton
              ref={trigger}
              {...(refused && { variant: "primary" as const })}
              label={intl.formatMessage({ id: "pending.startOver" })}
              onPress={ask}
              disabled={busy}
            />
            {!refused && (
              <PillButton
                variant="primary"
                label={intl.formatMessage({ id: busy ? "pending.finishing" : "pending.tryAgain" })}
                onPress={onResume}
                disabled={busy}
              />
            )}
          </>
        )
      }
    >
      <Panel gap="lg">
        <Text variant="headline" role="heading">
          {intl.formatMessage({
            id: busy ? say.busyTitle : refused ? say.refusedTitle : say.title,
          })}
        </Text>
        {!refused && <Text>{intl.formatMessage({ id: say.body })}</Text>}
        {problem !== null && !busy && <ProblemNotice problem={problem} />}
      </Panel>
    </ActionScreen>
  );
}

export function Damaged({
  reason,
  busy,
  problem,
  onRemove,
}: {
  reason: "damaged" | "other_hub";
  busy: boolean;
  problem: Problem | null;
  onRemove: () => void;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation();
  const other = reason === "other_hub";
  return (
    <ActionScreen
      testID="damaged"
      actions={
        confirming ? (
          <Confirm
            question={intl.formatMessage({ id: "damaged.confirm" })}
            confirmLabel={intl.formatMessage({ id: "damaged.confirmRemove" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={onRemove}
            onCancel={cancel}
            busy={busy}
          />
        ) : (
          <PillButton
            ref={trigger}
            label={intl.formatMessage({ id: "damaged.remove" })}
            onPress={ask}
            disabled={busy}
          />
        )
      }
    >
      <Panel gap="lg">
        <Icon name="warning" decorative />
        <Text variant="headline" role="heading">
          {intl.formatMessage({ id: other ? "damaged.otherHubTitle" : "damaged.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: other ? "damaged.otherHubBody" : "damaged.body" })}</Text>
        {problem !== null && <ProblemNotice problem={problem} />}
      </Panel>
    </ActionScreen>
  );
}

/**
 * The store did not answer, so the app cannot tell whether this browser
 * holds an account. It says so and offers to try again, and never offers to
 * create an account: a person could take a stored one for gone.
 */
export function StoreFailed({
  busy,
  problem,
  onRetry,
}: {
  busy: boolean;
  problem: Problem | null;
  onRetry: () => void;
}) {
  const intl = useIntl();
  return (
    <ActionScreen
      testID="store-failed"
      actions={
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "common.tryAgain" })}
          onPress={onRetry}
          disabled={busy}
        />
      }
    >
      <Panel gap="lg">
        <Icon name="warning" decorative />
        <Text variant="headline" role="heading">
          {intl.formatMessage({ id: "storeFailed.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "storeFailed.body" })}</Text>
        {problem !== null && problem.kind !== "storage" && !busy && (
          <ProblemNotice problem={problem} />
        )}
      </Panel>
    </ActionScreen>
  );
}

/**
 * The handle and the display name. It asks the hub for the account's profile
 * first: if there is one, for example because the app closed after saving it
 * or the onboarding step was lost, onboarding ends. A save replaces the whole
 * profile, so the form shows only once the hub answered that there is none.
 * Until then the screen shows one line, and after a failed read a way to try
 * again, never the form.
 *
 * If the hub no longer accepts this device's key, nothing here can work,
 * so the notice offers the account screen, which signs out.
 */
export function ProfileSetup({
  api,
  passkeyNext = false,
  onDone,
}: {
  api: AccountApi;
  /** Whether saving goes on to the system's sheet for a passkey. */
  passkeyNext?: boolean;
  /** `saved`: the person pressed the button just now, and did not have a profile before. */
  onDone: (saved: boolean) => void;
}) {
  const intl = useIntl();
  const router = useRouter();
  const done = useRef(onDone);
  done.current = onDone;
  const [read, setRead] = useState<
    { kind: "reading" } | { kind: "none" } | { kind: "failed"; problem: Problem }
  >({ kind: "reading" });
  const [attempt, setAttempt] = useState(0);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `attempt` starts a new read.
  useEffect(() => {
    let live = true;
    api.readProfile().then(
      (answer) => {
        if (!live) return;
        // A profile exists: onboarding ends, and the line stays until it does.
        if (answer.ok && answer.value !== null) done.current(false);
        else if (answer.ok) setRead({ kind: "none" });
        else setRead({ kind: "failed", problem: answer.problem });
      },
      () => {
        if (live) setRead({ kind: "failed", problem: { kind: "unexpected" } });
      },
    );
    return () => {
      live = false;
    };
  }, [api, attempt]);
  const signOut = {
    label: intl.formatMessage({ id: "account.signOut" }),
    onPress: () => router.push("/account"),
  };
  if (read.kind !== "none") {
    return (
      <ActionScreen testID="profile-setup">
        <Panel gap="lg">
          {/* The same heading as the form's, so a screen reader that lands
              here hears which step this is before the line under it. */}
          <Text variant="headline" role="heading">
            {intl.formatMessage({ id: "account.title" })}
          </Text>
          {read.kind === "reading" ? (
            <Text tone="muted" aria-live="polite">
              {intl.formatMessage({ id: "profileSetup.checking" })}
            </Text>
          ) : (
            <ProblemNotice
              problem={read.problem}
              action={
                read.problem.kind === "device_not_accepted"
                  ? signOut
                  : {
                      label: intl.formatMessage({ id: "common.tryAgain" }),
                      onPress: () => {
                        setRead({ kind: "reading" });
                        setAttempt((n) => n + 1);
                      },
                    }
              }
            />
          )}
        </Panel>
      </ActionScreen>
    );
  }
  return (
    <ProfileForm
      testID="profile-setup"
      api={api}
      withBio={false}
      title={intl.formatMessage({ id: "profileSetup.title" })}
      intro={intl.formatMessage({
        id: passkeyNext ? "profileSetup.bodyPasskey" : "profileSetup.body",
      })}
      submitLabel={intl.formatMessage({
        id: passkeyNext ? "profileSetup.savePasskey" : "profileSetup.save",
      })}
      // The account exists from here on, so its export and deletion are a tap away.
      secondary={{
        label: intl.formatMessage({ id: "account.title" }),
        onPress: () => router.push("/account"),
      }}
      problemAction={(problem) => (problem.kind === "device_not_accepted" ? signOut : undefined)}
      onSaved={() => onDone(true)}
    />
  );
}

/** The person's own deletion is named as such; every other reason follows a sign-out. */
function signedOutTitle(gone: GoneReason | null): MessageId {
  switch (gone) {
    case "deletion_accepted":
      return "signedOut.deletionTitle";
    case "account_deleted":
    case "unknown_account":
    case null:
      return "signedOut.title";
  }
}

/** What Whitespace answered, which the app cannot check: the answers are unsigned. */
function signedOutBody(gone: GoneReason | null): MessageId {
  switch (gone) {
    case "deletion_accepted":
      return "signedOut.deletionBody";
    case "account_deleted":
      return "signedOut.deletedBody";
    case "unknown_account":
      return "signedOut.goneBody";
    case null:
      return "signedOut.body";
  }
}

/**
 * This device signed out while it still held the recovery phrase, which can
 * be the only copy, so the screen offers to write it down. If the hub
 * answered that it deleted the account, or has none with this id, the
 * screen says only that: the answer is unsigned, so it does not promise
 * that nobody can use the key, and its question before the removal keeps
 * the warning for the case that the hub does have the account.
 */
export function SignedOut({
  gone,
  busy,
  problem,
  lock,
  read,
  onKept,
  onRemove,
}: {
  gone: GoneReason | null;
  busy: boolean;
  problem: Problem | null;
  lock?: ScreenLock | undefined;
  read: () => Promise<Outcome<readonly string[]>>;
  /** Deletes the phrase, and the record with it, once the person has it on paper. */
  onKept: () => Promise<Problem | null>;
  onRemove: () => void;
}) {
  const intl = useIntl();
  const { confirming, ask, cancel, trigger } = useConfirmation(gone);
  const [writing, setWriting] = useState(false);
  if (writing) {
    return (
      <KeepPhrase
        lock={lock}
        read={read}
        onKept={onKept}
        onLater={() => setWriting(false)}
        askLater={false}
      />
    );
  }
  // Of no use for an account that Whitespace says is deleted.
  const useful = gone === null || gone === "unknown_account";
  return (
    <ActionScreen
      testID="signed-out"
      actions={
        confirming ? (
          <Confirm
            question={intl.formatMessage({
              id: gone === null ? "signedOut.confirm" : "signedOut.goneConfirm",
            })}
            confirmLabel={intl.formatMessage({ id: "signedOut.confirmRemove" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={onRemove}
            onCancel={cancel}
            busy={busy}
          />
        ) : (
          <>
            <PillButton
              ref={trigger}
              label={intl.formatMessage({ id: "signedOut.remove" })}
              onPress={ask}
              disabled={busy}
            />
            {useful && (
              <PillButton
                variant="primary"
                label={intl.formatMessage({ id: "account.phraseWrite" })}
                onPress={() => setWriting(true)}
                disabled={busy}
              />
            )}
          </>
        )
      }
    >
      <Panel gap="lg">
        <Icon name="signOut" decorative />
        <Text variant="headline" role="heading">
          {intl.formatMessage({ id: signedOutTitle(gone) })}
        </Text>
        <Text>{intl.formatMessage({ id: signedOutBody(gone) })}</Text>
        {useful && <Text>{intl.formatMessage({ id: "signedOut.write" })}</Text>}
        {problem !== null && <ProblemNotice problem={problem} />}
      </Panel>
    </ActionScreen>
  );
}
