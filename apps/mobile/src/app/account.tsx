import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useState } from "react";
import { useIntl } from "react-intl";
import { ReadersPanel } from "../account/Readers";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { REQUESTS_PATH } from "../collaborations/routes";
import { CollectionsPanel } from "../collections/OwnCollections";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { COSTS_PATH } from "../costs/routes";
import { DEVICES_PATH } from "../devices/devices";
import { EmailPanel } from "../email/EmailScreen";
import { LegalLinks } from "../legal/LegalLinks";
import { MESSAGES_OFFERED } from "../messages/offered";
import { MESSAGE_BACKUP_PATH } from "../messages/routes";
import { MoneyPanel } from "../money/ReceiveScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { PhotoComputerPanel } from "../node/PhotoComputer";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { ORGANISATIONS_PATH } from "../organisations/routes";
import { PASSKEYS_PATH, type WaySaved } from "../passkeys/passkeys";
import { useLeave } from "../people/useLeave";
import { PROJECTS_PATH } from "../projects/routes";
import { PushControl } from "../push/PushControl";
import type { SessionState } from "../session/controller";
import type { Problem } from "../session/problems";
import { needsOnboarding, useSession } from "../session/SessionProvider";
import { storesFor, useSnapshot } from "../state/accountStores";
import { KeptStoriesPanel, useHoldsKept } from "../stories/KeptStories";
import { ifDecides } from "../voice/decides";

/** What a person does with others, each with the way there. */
const WITH_OTHERS = [
  {
    title: "organisations.title",
    what: "organisations.what",
    link: "organisations.link",
    path: ORGANISATIONS_PATH,
  },
  {
    title: "projects.title",
    what: "projects.what",
    link: "projects.link",
    path: PROJECTS_PATH,
  },
  ...(COLLABORATIONS_OFFERED
    ? ([
        {
          title: "collaborations.title",
          what: "collaborations.intro",
          link: "collaborations.link",
          path: REQUESTS_PATH,
        },
      ] as const)
    : []),
] as const;

/** What a sign-out sees to first: the backup of the messages, and giving the composer's post up. */
type Kept = "messages" | "post";

/** What a sign-out that this stopped goes without, if the person signs out anyway, and what that means. */
const ANYWAY: Partial<Record<Problem["kind"], readonly [Kept, MessageId | null]>> = {
  // The problem says what is lost.
  backup: ["messages", null],
  post_settling: ["post", "account.signOutAnywayBody"],
};

/**
 * The account, in the order people come for something: what is new, the
 * devices and the words, who sees what, organisations, projects and
 * requests to work together,
 * decisions and reports, the data, costs, the legal texts and money. Signing out
 * follows the identity protocol: the hub records the sign-out, then the
 * device deletes its key.
 */
export default function AccountScreen() {
  const { state, actions } = useSession();
  if (state.status !== "signed_in") return null;
  const signOut = async (without: readonly Kept[]) => {
    const { draft, partDrafts, conversations } = storesFor(state.api);
    const drafts = [draft, ...partDrafts.all()];
    // All of it while the hub still accepts this device, and the messages
    // first: without them the person may stay, and then with the post.
    await actions.signOut(async () => {
      const lost = without.includes("messages") ? null : await conversations.backup.beforeSignOut();
      if (lost !== null) return lost;
      for (const one of drafts) {
        const gate = await one.beforeSignOut(!without.includes("post"));
        if (!gate.ok) return gate.problem;
      }
      return null;
    });
    if (actions.getState().status === "signed_in") for (const one of drafts) one.signOutFailed();
  };
  return (
    <SignedInDevice key={state.record} state={state} signOut={(without) => void signOut(without)} />
  );
}

function SignedInDevice({
  state,
  signOut,
}: {
  state: Extract<SessionState, { status: "signed_in" }>;
  signOut: (without: readonly Kept[]) => void;
}) {
  const intl = useIntl();
  const router = useRouter();
  const linkTo = useLinkTo();
  const leave = useLeave(needsOnboarding(state) ? "/welcome" : "/profile");
  // A post the composer began to publish. Signing out gives it up at the
  // hub first, so the question says so, and closes if that changes while
  // it is open.
  const { draft, partDrafts } = storesFor(state.api);
  const isPostPending = useSnapshot(draft).pending !== "none";
  const atStake = useSnapshot(partDrafts) === "pending" || isPostPending;
  // The tab bar asks the hub (`useNewMark`).
  const fresh = useSnapshot(storesFor(state.api).newNotifications);
  const nodeAccounts = useSnapshot(storesFor(state.api).nodes);
  const holdsKept = useHoldsKept(state.api);
  const asks: MessageId[] = ["account.confirm"];
  if (MESSAGES_OFFERED) asks.push("account.confirmMessages");
  if (holdsKept) asks.push("account.confirmKept");
  if (state.phraseDue) asks.push("account.confirmDue");
  if (atStake) asks.push("account.confirmUnsent");
  const { confirming, askAfter, further, cancel, trigger } = useConfirmation(asks.join());
  if (further !== null) asks.push(further);
  const [without, setWithout] = useState<readonly Kept[]>([]);
  const anyway = state.problem && ANYWAY[state.problem.kind];
  const running = state.busy;
  const busy = running !== null;
  return (
    <ActionScreen
      testID="account"
      back={leave}
      actions={
        confirming ? (
          <Confirm
            question={asks.map((id) => intl.formatMessage({ id })).join(" ")}
            confirmLabel={intl.formatMessage({ id: "account.signOut" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => {
              cancel();
              setWithout([]);
              signOut([]);
            }}
            onCancel={cancel}
            busy={busy}
          />
        ) : (
          <PillButton
            ref={trigger}
            variant="primary"
            label={intl.formatMessage({
              id:
                running === "delete"
                  ? "account.deleting"
                  : running === "sign_out"
                    ? "account.signingOut"
                    : "account.signOut",
            })}
            onPress={() => void askAfter(() => ifDecides(state.api, "account.confirmDecides"))}
            disabled={busy}
          />
        )
      }
    >
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "account.title" })}
      </Text>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "notifications.title" })}
        </Text>
        <Text>{intl.formatMessage({ id: "notifications.accountBody" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: fresh ? "notifications.linkNew" : "notifications.link" })}
          {...linkTo("/inbox")}
          disabled={busy}
        />
        <PillButton
          label={intl.formatMessage({ id: MESSAGES_OFFERED ? "messagePush.link" : "news.link" })}
          {...linkTo("/news")}
          disabled={busy}
        />
      </Panel>
      {!needsOnboarding(state) && (
        <Panel gap="lg">
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "account.devicesTitle" })}
          </Text>
          <PushControl push={storesFor(state.api).push} />
          <PillButton
            label={intl.formatMessage({ id: "devices.title" })}
            {...linkTo(DEVICES_PATH)}
            disabled={busy}
          />
        </Panel>
      )}
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "account.deviceTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "account.body" })}</Text>
        {state.problem !== null && <ProblemNotice problem={state.problem} />}
        {anyway && (
          // The sign-out stopped: the messages are in no backup, or a copy of
          // the pending post may still arrive. Waiting is the default; a person
          // is never kept signed in against their will (app README, "Decisions").
          <>
            {anyway[1] !== null && <Text>{intl.formatMessage({ id: anyway[1] })}</Text>}
            <PillButton
              label={intl.formatMessage({ id: "account.signOutAnyway" })}
              onPress={() => {
                const next = [...without, anyway[0]];
                setWithout(next);
                signOut(next);
              }}
              disabled={busy}
            />
          </>
        )}
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "account.keepTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: wayBackOf(state) })}</Text>
        {!state.phraseDue && !needsOnboarding(state) && (
          <Text>{intl.formatMessage({ id: "account.phraseSeen" })}</Text>
        )}
        {state.phraseDue && (
          <PillButton
            label={intl.formatMessage({
              id: state.waySaved ? SAVED[state.waySaved].check : "account.keep",
            })}
            {...linkTo("/recovery-phrase")}
            disabled={busy}
          />
        )}
        {!needsOnboarding(state) && (
          <>
            <Text>{intl.formatMessage({ id: "passkeys.accountBody" })}</Text>
            <PillButton
              label={intl.formatMessage({ id: "passkeys.title" })}
              {...linkTo(PASSKEYS_PATH)}
              disabled={busy}
            />
          </>
        )}
      </Panel>
      {MESSAGES_OFFERED && !needsOnboarding(state) && (
        <Panel gap="lg">
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "messages.backup.title" })}
          </Text>
          <Text>{intl.formatMessage({ id: "messages.backup.accountBody" })}</Text>
          <PillButton
            label={intl.formatMessage({ id: "messages.backup.link" })}
            {...linkTo(MESSAGE_BACKUP_PATH)}
            disabled={busy}
          />
        </Panel>
      )}
      <ReadersPanel disabled={busy} />
      <CollectionsPanel disabled={busy} />
      <KeptStoriesPanel disabled={busy} />
      <PhotoComputerPanel disabled={busy} />
      {nodeAccounts.length > 0 && (
        <Panel gap="lg">
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "node.title" })}
          </Text>
          <Text>{intl.formatMessage({ id: "node.accountBody" })}</Text>
          <PillButton
            label={intl.formatMessage({ id: "node.link" })}
            {...linkTo("/own-computers")}
            disabled={busy}
          />
        </Panel>
      )}
      {!needsOnboarding(state) &&
        WITH_OTHERS.map(({ title, what, link, path }) => (
          <Panel key={path} gap="lg">
            <Text variant="title" level={2}>
              {intl.formatMessage({ id: title })}
            </Text>
            <Text>{intl.formatMessage({ id: what })}</Text>
            <PillButton
              label={intl.formatMessage({ id: link })}
              {...linkTo(path)}
              disabled={busy}
            />
          </Panel>
        ))}
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "statements.accountTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "statements.accountBody" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: "statements.link" })}
          onPress={() => router.push("/decisions")}
          disabled={busy}
        />
        <Text>{intl.formatMessage({ id: "reports.accountBody" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: "reports.link" })}
          onPress={() => router.push("/reports")}
          disabled={busy}
        />
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "account.dataTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "account.dataBody" })}</Text>
        <PillButton
          label={intl.formatMessage({ id: "account.export" })}
          onPress={() => router.push("/export-data")}
          disabled={busy}
        />
        <PillButton
          label={intl.formatMessage({ id: "account.delete" })}
          onPress={() => router.push("/delete-account")}
          disabled={busy}
        />
        <PillButton
          label={intl.formatMessage({ id: "footprint.link" })}
          onPress={() => router.push("/footprint")}
          disabled={busy}
        />
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "costs.accountTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "costs.accountBody" })}</Text>
        <PillButton label={intl.formatMessage({ id: "costs.link" })} {...linkTo(COSTS_PATH)} />
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "legal.accountTitle" })}
        </Text>
        <Text>{intl.formatMessage({ id: "legal.accountBody" })}</Text>
        <LegalLinks />
      </Panel>
      {/* Last, since it shows once the hub has answered: it moves nothing a person reads. */}
      {!needsOnboarding(state) && <MoneyPanel api={state.api} disabled={busy} />}
      {!needsOnboarding(state) && <EmailPanel api={state.api} disabled={busy} />}
    </ActionScreen>
  );
}

/** What the page says of a way back that the hub has and nobody saw work. */
const SAVED = {
  passkey: { body: "account.passkeySaved", check: "passkey.check.title" },
  keyFile: { body: "account.keyFileSaved", check: "keyFile.check.title" },
} as const satisfies Record<WaySaved, Record<"body" | "check", MessageId>>;

/** What the page says of the way back into the account. */
function wayBackOf(state: {
  readonly phraseDue: boolean;
  readonly waySaved?: WaySaved;
}): MessageId {
  if (!state.phraseDue) return "account.phraseKept";
  return state.waySaved ? SAVED[state.waySaved].body : "account.phraseDue";
}
