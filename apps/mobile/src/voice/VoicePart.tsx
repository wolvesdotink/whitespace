import type { KeyDevice, KeyKind, KeyMember } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Panel, PillButton, Text } from "@whitespace/ui";
import { useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { COLLABORATIONS_OFFERED } from "../collaborations/offered";
import { requestsPath } from "../collaborations/routes";
import { organisationCollectionsHref } from "../collections/routes";
import type { FocusTarget } from "../components/focus";
import { focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { DEVICES_PATH } from "../devices/devices";
import { isolate } from "../i18n/isolate";
import { Section } from "../members/Section";
import type { Change } from "../members/useChange";
import { organisationPaidHref } from "../money/routes";
import { useLinkTo } from "../navigation/useLinkTo";
import { OWN_COMPUTER_OPEN } from "../node/open";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Organisation } from "../organisations/api";
import {
  organisationBlocksHref,
  organisationComputerHref,
  organisationDecisionsHref,
  organisationDevicesHref,
  organisationExportHref,
  organisationFootprintHref,
  organisationInboxHref,
  organisationKeyHref,
  organisationPostsHref,
  organisationProjectsHref,
  organisationReportsHref,
} from "../organisations/routes";
import { nameOf } from "../people/PeopleList";
import type { AccountApi, Outcome } from "../session/controller";
import { type Byline, bylinesOf, storesFor, useSnapshot } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { canShutOut, type Voice } from "./api";
import { MainKeyQuestion } from "./MainKeyQuestion";
import { Renew } from "./Renew";

type Shown = Voice & {
  /** Empty for whoever lets nobody in. */
  readonly members: readonly KeyMember[];
  readonly bylines: ReadonlyMap<string, Byline>;
  /** For an owner: since when somebody who could post is gone or lost a device. */
  readonly dueSince: number | null;
};

async function readShown(
  api: AccountApi,
  { id, role }: Pick<Organisation, "id" | "role">,
): Promise<Outcome<Shown>> {
  const looked = await api.voice.lookAgain(id);
  if (!looked.ok) return looked;
  const voice = await api.voice.read(id);
  if (!voice.ok) return voice;
  const manages = role === "admin" || role === "owner";
  const lets = manages && voice.value.held.length > 0;
  const members = lets ? await api.voice.readMembers(id) : { ok: true as const, value: [] };
  if (!members.ok) return members;
  const due =
    role === "owner" && voice.value.exists
      ? await api.voice.readDueSince(id)
      : { ok: true as const, value: null };
  if (!due.ok) return due;
  const accounts = members.value.map(({ account }) => account);
  const bylines = await bylinesOf(api, accounts);
  const dueSince = due.value;
  return { ok: true, value: { ...voice.value, members: members.value, bylines, dueSince } };
}

/** The devices of `member` for which the hub keeps no share of the key `kind`. */
const without = ({ devices }: KeyMember, kind: KeyKind) =>
  devices.filter(({ holds }) => !holds.includes(kind));

/** Whether the person compared the code of `member`. */
const known = ({ confirmed }: KeyMember) => confirmed === "voice" || confirmed === "root";

/**
 * Whether this device can post as the organisation, and what an owner or
 * admin does about the others: set it up, and let each member in once, after
 * they compared codes. Further devices of a member they let in follow when
 * this part opens; it names each before it passes anything on.
 */
export function VoicePart({
  api,
  page,
  change,
}: {
  api: AccountApi;
  page: Organisation;
  change: Change;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const { announcer } = storesFor(api);
  const { id, role } = page;
  const from = isolate(page.name);
  const manages = role === "admin" || role === "owner";
  const [shown, setShown] = useState<Outcome<Shown> | null>(null);
  const [further, setFurther] = useState<readonly KeyDevice[]>([]);
  const [overtaken, setOvertaken] = useState(false);
  const start = useRef<FocusTarget>(null);
  const read = useCallback(async () => {
    const answer = await readShown(api, { id, role });
    setShown(answer);
    return answer;
  }, [api, id, role]);
  /** Reads all of it, and lets in what is missing of the members the person knows. */
  const look = useCallback(async () => {
    const answer = await read();
    if (!answer.ok || !answer.value.held.includes("voice")) return;
    const sure = answer.value.members.filter(known);
    setFurther(sure.flatMap((member) => without(member, "voice")));
  }, [read]);
  const open = useCallback(async () => {
    setShown(null);
    await look();
  }, [look]);
  useEffect(() => void open(), [open]);
  // After the page named them.
  useEffect(() => {
    if (further.length === 0) return;
    void api.voice.share(id, "voice", further).then((answer) => {
      if (answer.ok) void read();
      else setShown(answer);
    });
  }, [api, id, further, read]);

  const say = (message: MessageId, name = from) =>
    intl.formatMessage({ id: message }, { name, from });
  const called = (account: string, { bylines }: Shown) =>
    isolate(nameOf(bylines.get(account) ?? { kind: "unknown" }, intl));
  const setUp = async () => {
    const send = () => api.voice.setUp(id);
    // Also when the person sends it again from the notice of the change.
    const done = await change.run(send, (made) => {
      setOvertaken(made === "other_owner");
      if (made === "done") announcer.say("voice.isSetUp");
      focus(start.current);
      void look();
    });
    if (!done) await look();
  };
  const letIn = async (member: KeyMember, kind: KeyKind, name: string) => {
    const { account, code } = member;
    const done = await change.run(
      async () => {
        const kept = await api.voice.confirm(id, account, code ?? "", kind);
        return kept.ok ? api.voice.share(id, kind, without(member, kind)) : kept;
      },
      () => {
        announcer.say(kind === "voice" ? "voice.isIn" : "voice.canDecide", { name, from });
        focus(start.current);
        void look();
      },
    );
    if (!done) await look();
    return done;
  };

  const body = () => {
    if (shown === null) return <Text tone="muted">{say("voice.loading")}</Text>;
    if (!shown.ok) {
      return (
        <ProblemNotice
          problem={shown.problem}
          action={{ label: say("common.tryAgain"), onPress: () => void open() }}
        />
      );
    }
    const { value } = shown;
    const { exists, held, damaged, unfinished } = value;
    if (!exists) {
      return (
        <>
          <Text>
            {say(unfinished ? "voice.unfinished" : role === "owner" ? "voice.offer" : "voice.none")}
          </Text>
          {role === "owner" && (
            <>
              <Text>{say("voice.alone")}</Text>
              <PillButton
                label={say(unfinished ? "voice.goOn" : "voice.setUp")}
                onPress={() => void setUp()}
                disabled={change.busy}
              />
            </>
          )}
        </>
      );
    }
    const can = held.includes("voice");
    const decides = canShutOut(role, value);
    const deciding = value.members
      .flatMap(({ devices }) => devices)
      .filter(({ holds }) => holds.includes("root"));
    return (
      <>
        {overtaken && !can && <Text>{say("voice.otherOwner")}</Text>}
        <Text>
          {say(
            can
              ? "voice.can"
              : decides
                ? "voice.renewsItself"
                : damaged.includes("voice")
                  ? "voice.damaged"
                  : "voice.waits",
          )}
        </Text>
        {role === "owner" && (
          <Renew
            api={api}
            id={id}
            from={from}
            since={value.dueSince}
            begun={value.replacing}
            can={decides}
            always={decides && !can}
            change={change}
            onDone={look}
          />
        )}
        {!can && <PillButton label={say("voice.seeCode")} {...linkTo(DEVICES_PATH)} />}
        {decides && deciding.length <= 1 && <Text>{say("voice.stillAlone")}</Text>}
        {!decides && damaged.includes("root") && <Text>{say("voice.damagedDecides")}</Text>}
        {further.map((device) => (
          <Text key={device.id} testID="voice-further">
            {intl.formatMessage(
              { id: "voice.further" },
              { name: called(device.account, value), from, date: dateOf(device.addedAt) },
            )}
          </Text>
        ))}
        {(can ? value.members : []).map((member) => (
          <MemberAccess
            key={member.account}
            member={member}
            self={member.account === api.account}
            name={called(member.account, value)}
            from={from}
            decides={decides}
            busy={change.busy}
            letIn={letIn}
          />
        ))}
        {can && manages && <Text tone="muted">{say("voice.missing")}</Text>}
        <PillButton label={say("voicePosts.title")} {...linkTo(organisationPostsHref(id))} />
        <InboxLink api={api} organisation={id} />
        <PillButton
          label={say("collections.voice.title")}
          {...linkTo(organisationCollectionsHref(id))}
        />
        <PillButton
          label={say("statements.voice.title")}
          {...linkTo(organisationDecisionsHref(id))}
        />
        {manages && (
          <>
            <PillButton label={say("voice.seeDevices")} {...linkTo(organisationDevicesHref(id))} />
            <PillButton label={say("mainKey.title")} {...linkTo(organisationKeyHref(id))} />
            <PillButton
              label={say("projects.voice.title")}
              {...linkTo(organisationProjectsHref(id))}
            />
            {COLLABORATIONS_OFFERED && (
              <>
                <PillButton label={say("collaborations.linkFor")} {...linkTo(requestsPath(id))} />
                {role === "owner" && (
                  <PillButton
                    label={say("money.paid.title")}
                    {...linkTo(organisationPaidHref(id))}
                  />
                )}
                <PillButton
                  label={say("reports.voice.title")}
                  {...linkTo(organisationReportsHref(id))}
                />
              </>
            )}
            <PillButton label={say("block.listLink")} {...linkTo(organisationBlocksHref(id))} />
            <PillButton
              label={say("footprint.voice.title")}
              {...linkTo(organisationFootprintHref(id))}
            />
            {role === "owner" && (
              <PillButton
                label={say("exportData.voice.title")}
                {...linkTo(organisationExportHref(id))}
              />
            )}
            {OWN_COMPUTER_OPEN && (
              <PillButton
                label={say("computer.voice.title")}
                {...linkTo(organisationComputerHref(id))}
              />
            )}
          </>
        )}
      </>
    );
  };
  return (
    <Section title={say("voice.title")} start={start}>
      {shown?.ok && shown.value.asked !== null && (
        <MainKeyQuestion
          api={api}
          id={id}
          from={from}
          website={page.website}
          asked={shown.value.asked}
          change={change}
          start={start}
          onDone={look}
        />
      )}
      <Panel gap="md" testID="voice">
        {body()}
      </Panel>
    </Section>
  );
}

/** The way to the organisation's notifications, which says whether it has a new one. It asks once, when it shows. */
function InboxLink({ api, organisation }: { api: AccountApi; organisation: string }) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const mark = storesFor(api).newNotificationsOf(organisation);
  const fresh = useSnapshot(mark);
  useEffect(() => void mark.check(), [mark]);
  return (
    <PillButton
      label={intl.formatMessage({
        id: fresh ? "notifications.voice.linkNew" : "notifications.voice.title",
      })}
      {...linkTo(organisationInboxHref(organisation))}
    />
  );
}

/** What is still to do for a member; nothing once their devices have it all. */
function MemberAccess({
  member,
  self,
  name,
  from,
  decides,
  busy,
  letIn,
}: {
  member: KeyMember;
  self: boolean;
  name: string;
  from: string;
  /** Whether this device can pass on the right to shut devices out. */
  decides: boolean;
  busy: boolean;
  letIn: (member: KeyMember, kind: KeyKind, name: string) => Promise<boolean>;
}) {
  const intl = useIntl();
  const { confirmed, code, owner, cameBackAt } = member;
  const kind =
    !known(member) && without(member, "voice").length > 0
      ? "voice"
      : decides && owner && without(member, "root").length > 0
        ? "root"
        : null;
  const { confirming, ask, cancel, close, trigger } = useConfirmation(`${kind} ${code}`);
  if (kind === null) return null;
  const say = (id: MessageId) => intl.formatMessage({ id }, { name, from, code });
  if (code === null) return <Text>{say("voice.noCode")}</Text>;
  // The hub says who is an owner, so the person confirms that as well.
  const [label, question, yes]: readonly [MessageId, MessageId, MessageId] =
    kind === "voice"
      ? ["voice.letIn", "voice.letInConfirm", "voice.sameCode"]
      : self
        ? ["voice.decideMyself", "voice.decideMyselfConfirm", "voice.decideMyself"]
        : ["voice.letDecide", "voice.letDecideConfirm", "voice.ownerSameCode"];
  return (
    <>
      {cameBackAt !== null ? (
        <Text>
          {intl.formatMessage(
            { id: "voice.cameBack" },
            { name, date: new Date(cameBackAt * 1000) },
          )}
        </Text>
      ) : (
        confirmed === "other_code" && <Text>{say("voice.otherCode")}</Text>
      )}
      {confirming ? (
        <Confirm
          question={say(question)}
          confirmLabel={say(yes)}
          cancelLabel={say("common.cancel")}
          onConfirm={() => void letIn(member, kind, name).then((done) => done && close())}
          onCancel={cancel}
          busy={busy}
          inScroll
        />
      ) : (
        <PillButton ref={trigger} label={say(label)} onPress={ask} disabled={busy} />
      )}
    </>
  );
}
