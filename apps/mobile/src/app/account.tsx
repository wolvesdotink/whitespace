import type { MessageId } from "@whitespace/i18n";
import { LinkRow, Panel, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { useState } from "react";
import { useIntl } from "react-intl";
import { QualityRow } from "../account/Quality";
import { ReadersRow } from "../account/Readers";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { REQUESTS_PATH } from "../collaborations/routes";
import { CollectionsRow } from "../collections/OwnCollections";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { RowSection } from "../components/RowSection";
import { COSTS_PATH } from "../costs/routes";
import { DEVICES_PATH } from "../devices/devices";
import { EmailSection } from "../email/EmailScreen";
import { LegalRows } from "../legal/LegalLinks";
import { MESSAGES_OFFERED } from "../messages/offered";
import { MESSAGE_BACKUP_PATH } from "../messages/routes";
import { MoneySection } from "../money/ReceiveScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { PhotoComputerRow } from "../node/PhotoComputer";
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
import { KeptStoriesRow, useHoldsKept } from "../stories/KeptStories";
import { ifDecides } from "../voice/decides";

/** What a person does with others, each with the way there. */
const WITH_OTHERS = [
  {
    icon: "building",
    title: "organisations.link",
    what: "organisations.what",
    path: ORGANISATIONS_PATH,
  },
  { icon: "folder", title: "projects.link", what: "projects.what", path: PROJECTS_PATH },
  ...(COLLABORATIONS_OFFERED
    ? ([
        {
          icon: "briefcase",
          title: "collaborations.link",
          what: "collaborations.intro",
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
  const say = (id: MessageId) => intl.formatMessage({ id });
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
      <Text variant="headline" level={1}>
        {say("account.title")}
      </Text>
      <RowSection title={say("notifications.title")}>
        <LinkRow
          icon="bell"
          title={say(fresh ? "notifications.linkNew" : "notifications.link")}
          {...linkTo("/inbox")}
          disabled={busy}
          mark={fresh}
        />
        <LinkRow
          icon="megaphone"
          title={say(MESSAGES_OFFERED ? "messagePush.link" : "news.link")}
          {...linkTo("/news")}
          disabled={busy}
        />
      </RowSection>
      {!needsOnboarding(state) && (
        <>
          <RowSection title={say("account.devicesTitle")}>
            <LinkRow
              icon="devices"
              title={say("devices.title")}
              {...linkTo(DEVICES_PATH)}
              disabled={busy}
            />
          </RowSection>
          <Panel>
            <PushControl push={storesFor(state.api).push} />
          </Panel>
        </>
      )}
      <RowSection title={say("account.keepTitle")}>
        {state.phraseDue && (
          <LinkRow
            icon="key"
            title={say(state.waySaved ? SAVED[state.waySaved].check : "account.keep")}
            {...linkTo("/recovery-phrase")}
            disabled={busy}
          />
        )}
        {!needsOnboarding(state) && (
          <LinkRow
            icon="key"
            title={say("passkeys.title")}
            body={say("passkeys.accountBody")}
            {...linkTo(PASSKEYS_PATH)}
            disabled={busy}
          />
        )}
        {MESSAGES_OFFERED && !needsOnboarding(state) && (
          <LinkRow
            icon="message"
            title={say("messages.backup.title")}
            body={say("messages.backup.accountBody")}
            {...linkTo(MESSAGE_BACKUP_PATH)}
            disabled={busy}
          />
        )}
      </RowSection>
      <Panel gap="sm">
        <Text>{say(wayBackOf(state))}</Text>
        {!state.phraseDue && !needsOnboarding(state) && <Text>{say("account.phraseSeen")}</Text>}
      </Panel>
      <RowSection title={say("quality.accountTitle")}>
        <QualityRow disabled={busy} />
      </RowSection>
      <RowSection title={say("account.privacyTitle")}>
        <ReadersRow disabled={busy} />
        <LinkRow
          icon="shield"
          title={say("block.listLink")}
          {...linkTo("/blocked-accounts")}
          disabled={busy}
        />
        <CollectionsRow disabled={busy} />
        <KeptStoriesRow disabled={busy} />
        <PhotoComputerRow disabled={busy} />
        {nodeAccounts.length > 0 && (
          <LinkRow
            icon="storage"
            title={say("node.title")}
            body={say("node.accountBody")}
            {...linkTo("/own-computers")}
            disabled={busy}
          />
        )}
      </RowSection>
      {!needsOnboarding(state) && (
        <RowSection title={say("account.withOthersTitle")}>
          {WITH_OTHERS.map(({ icon, what, title, path }) => (
            <LinkRow
              key={path}
              icon={icon}
              title={say(title)}
              body={say(what)}
              {...linkTo(path)}
              disabled={busy}
            />
          ))}
        </RowSection>
      )}
      <RowSection title={say("statements.accountTitle")}>
        <LinkRow
          icon="megaphone"
          title={say("statements.link")}
          body={say("statements.accountBody")}
          onPress={() => router.push("/decisions")}
          disabled={busy}
        />
        <LinkRow
          icon="flag"
          title={say("reports.link")}
          body={say("reports.accountBody")}
          onPress={() => router.push("/reports")}
          disabled={busy}
        />
      </RowSection>
      <RowSection title={say("account.dataTitle")}>
        <LinkRow
          icon="download"
          title={say("account.export")}
          onPress={() => router.push("/export-data")}
          disabled={busy}
        />
        <LinkRow
          icon="chart"
          title={say("footprint.link")}
          onPress={() => router.push("/footprint")}
          disabled={busy}
        />
        <LinkRow
          icon="trash"
          title={say("account.delete")}
          onPress={() => router.push("/delete-account")}
          disabled={busy}
        />
      </RowSection>
      <RowSection title={say("legal.accountTitle")}>
        <LinkRow
          icon="wallet"
          title={say("costs.link")}
          body={say("costs.accountBody")}
          {...linkTo(COSTS_PATH)}
        />
        <LegalRows />
      </RowSection>
      <Panel gap="lg">
        <Text variant="title" level={2}>
          {say("account.deviceTitle")}
        </Text>
        <Text>{say("account.body")}</Text>
        {state.problem !== null && <ProblemNotice problem={state.problem} />}
        {anyway && (
          // The sign-out stopped: the messages are in no backup, or a copy of
          // the pending post may still arrive. Waiting is the default; a person
          // is never kept signed in against their will (app README, "Decisions").
          <>
            {anyway[1] !== null && <Text>{say(anyway[1])}</Text>}
            <PillButton
              label={say("account.signOutAnyway")}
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
      {/* Last, since they show once the hub has answered: they move nothing a person reads. */}
      {!needsOnboarding(state) && <MoneySection api={state.api} disabled={busy} />}
      {!needsOnboarding(state) && <EmailSection api={state.api} disabled={busy} />}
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
