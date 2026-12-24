import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useIntl } from "react-intl";
import { ReadersPanel } from "../account/Readers";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { REQUESTS_PATH } from "../collaborations/routes";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { COSTS_PATH } from "../costs/routes";
import { DEVICES_PATH } from "../devices/devices";
import { LegalLinks } from "../legal/LegalLinks";
import { MESSAGES_OFFERED } from "../messages/offered";
import { MoneyPanel } from "../money/ReceiveScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { PhotoComputerPanel } from "../node/PhotoComputer";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { ORGANISATIONS_PATH } from "../organisations/routes";
import { useLeave } from "../people/useLeave";
import { PROJECTS_PATH } from "../projects/routes";
import { PushControl } from "../push/PushControl";
import type { SessionState } from "../session/controller";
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
  const signOut = async (withdraw: boolean) => {
    const { draft } = storesFor(state.api);
    // The composer's pending post is given up first, while the hub still
    // accepts this device's deletions, unless the person chose to sign out
    // anyway while a copy of it may still arrive.
    await actions.signOut(async () => {
      const gate = await draft.beforeSignOut(withdraw);
      return gate.ok ? null : gate.problem;
    });
    if (actions.getState().status === "signed_in") draft.signOutFailed();
  };
  return (
    <SignedInDevice
      key={state.record}
      state={state}
      signOut={(withdraw) => void signOut(withdraw)}
    />
  );
}

function SignedInDevice({
  state,
  signOut,
}: {
  state: Extract<SessionState, { status: "signed_in" }>;
  /** Signs out, after giving the composer's pending post up when `withdraw`. */
  signOut: (withdraw: boolean) => void;
}) {
  const intl = useIntl();
  const router = useRouter();
  const linkTo = useLinkTo();
  const leave = useLeave(needsOnboarding(state) ? "/welcome" : "/profile");
  // A post the composer began to publish. Signing out gives it up at the
  // hub first, so the question says so, and closes if that changes while
  // it is open.
  const atStake = useSnapshot(storesFor(state.api).draft).pending !== "none";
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
              signOut(true);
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
          label={intl.formatMessage({ id: "news.link" })}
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
        {state.problem?.kind === "post_settling" && (
          // The sign-out stopped because a copy of the pending post may
          // still arrive. Waiting is the default; a person is never kept
          // signed in against their will (app README, "Decisions").
          <>
            <Text>{intl.formatMessage({ id: "account.signOutAnywayBody" })}</Text>
            <PillButton
              label={intl.formatMessage({ id: "account.signOutAnyway" })}
              onPress={() => signOut(false)}
              disabled={busy}
            />
          </>
        )}
      </Panel>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {intl.formatMessage({ id: "recovery.title" })}
        </Text>
        <Text>
          {intl.formatMessage({ id: state.phraseDue ? "account.phraseDue" : "account.phraseKept" })}
        </Text>
        {state.phraseDue && (
          <PillButton
            label={intl.formatMessage({ id: "account.phraseWrite" })}
            {...linkTo("/recovery-phrase")}
            disabled={busy}
          />
        )}
      </Panel>
      <ReadersPanel disabled={busy} />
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
    </ActionScreen>
  );
}
