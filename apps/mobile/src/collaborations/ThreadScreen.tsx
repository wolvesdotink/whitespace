import { Notice, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useIsFocused, useRouter } from "expo-router";
import { useCallback, useEffect, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { PagedEntries } from "../components/PagedEntries";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { NAMED_LABELS } from "../i18n/namedLabels";
import { managesPage } from "../members/api";
import { MEMBER_WORDS, withNames } from "../members/MemberScreen";
import { Section } from "../members/Section";
import { type Change, ChangeNotice, useChange } from "../members/useChange";
import { AskingButton } from "../messages/AskingButton";
import { whyNotStarted } from "../messages/group";
import { groupHref } from "../messages/routes";
import { type GroupFailure, isLive } from "../messages/store";
import { OpeningState, useConversations } from "../messages/useConversations";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { Organisation } from "../organisations/api";
import { CopyButton } from "../organisations/CopyButton";
import { BylineView } from "../page/Timeline";
import { bylineOf, personByline, personName } from "../people/PeopleList";
import { pageHref } from "../people/routes";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import { webAddress } from "../share/webAddress";
import { type Person, peopleOf, storesFor } from "../state/accountStores";
import { PagedList } from "../state/pagedList";
import { ActsFor } from "./ActsFor";
import type { CollaborationThread } from "./api";
import { requestsPath, threadHref } from "./routes";

type Member = CollaborationThread["people"][number] & { readonly person: Person };
type Shown = Omit<CollaborationThread, "people"> & {
  readonly people: readonly Member[];
  /** The organisation of the address, as the account reads it as a member. */
  readonly page: Organisation | null;
};

async function readShown(
  api: AccountApi,
  request: string,
  organisation: string | null,
): Promise<Outcome<Shown>> {
  const [answer, page] = await Promise.all([
    api.collaborations.readThread(request),
    organisation === null ? null : api.organisations.read(organisation),
  ]);
  if (!answer.ok) return answer;
  if (page?.ok === false) return page;
  const accounts = answer.value.people.map(({ account }) => account);
  const named = new Map((await peopleOf(api, accounts, new Map())).map((one) => [one.id, one]));
  const people = answer.value.people.flatMap((one) => {
    const person = named.get(one.account);
    return person === undefined ? [] : [{ ...one, person }];
  });
  return { ok: true, value: { ...answer.value, people, page: page?.value ?? null } };
}

/**
 * Who belongs to the messages about one accepted request, by the hub's list,
 * and the way to them: the group that this device is in, or a button that
 * starts it. An owner or admin who acts for an organisation also adds its
 * members here and takes them out. A person who hides that they are one reads
 * what the other side sees of them, and says here that they take part.
 */
export function ThreadScreen({
  api,
  request,
  organisation = null,
}: {
  api: AccountApi;
  request: string;
  /** For which organisation the account acts, if it is not a side itself. */
  organisation?: string | null;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const router = useRouter();
  const leave = useLeave(requestsPath(organisation));
  const { announcer } = storesFor(api);
  const { store, phase, conversations, problem } = useConversations(api, null);
  const [answer, again] = useRead(
    useCallback(() => readShown(api, request, organisation), [api, request, organisation]),
    false,
  );
  const change = useChange(again);
  const [busy, setBusy] = useState(false);
  const [started, setStarted] = useState<string | null>(null);
  const [failure, setFailure] = useState<GroupFailure | null>(null);
  const top = useRef<FocusTarget>(null);
  // The answer can come after the person went on to another page.
  const focused = useIsFocused();
  useEffect(() => {
    if (!focused || started === null) return;
    setStarted(null);
    router.push(groupHref(started));
  }, [focused, started, router]);
  const groups = conversations.filter(({ group, state }) => {
    return group?.thread === request && state !== "refused";
  });
  const group = groups.find(isLive) ?? groups.at(-1);
  if (!answer?.ok) {
    return (
      <ActionScreen testID="request-messages" back={leave}>
        {answer === null ? (
          <Text tone="muted" aria-live="polite">
            {intl.formatMessage({ id: "people.loading" })}
          </Text>
        ) : (
          <ProblemNotice
            problem={answer.problem}
            action={{
              label: intl.formatMessage({ id: "common.tryAgain" }),
              onPress: () => void again(),
            }}
          />
        )}
      </ActionScreen>
    );
  }
  const { people, open, side, waiting, page } = answer.value;
  const own = people.find(({ account }) => account === api.account);
  // Nobody adds them but they themselves, once they read what that tells.
  const waits = waiting.includes(api.account);
  const of = page === null ? "" : isolate(page.name);
  const address = webAddress(threadHref(request, organisation));
  const start = async () => {
    setBusy(true);
    setFailure(null);
    const done = await store.openThread(request);
    if ("id" in done) setStarted(done.id);
    else {
      setFailure(done);
      await again();
    }
    setBusy(false);
  };
  const name = ({ person }: Pick<Member, "person">) => isolate(personName(person, intl));
  /** Adds a member of the organisation, or takes one out. For the own account, says that it takes part or not. */
  const set = (account: string, who: string, belongs: boolean) =>
    change.run(
      async () => {
        const acting = api.collaborations.of(organisation);
        const done = await acting.nameForThread(request, account, belongs);
        return done.ok ? await again() : done;
      },
      ({ waiting }) => {
        const said =
          account === api.account
            ? belongs
              ? "joined"
              : "stopped"
            : !belongs
              ? "went"
              : waiting.includes(account)
                ? "asked"
                : "came";
        announcer.say(`collaborations.thread.${said}`, { name: who });
        focus(top.current);
        // Brings them in at once instead of within the hour.
        if (group !== undefined && isLive(group)) void store.openThread(request);
      },
    );
  const state = stateOf(answer.value, own, waits, group !== undefined, failure, intl);
  return (
    <ActionScreen
      testID="request-messages"
      back={leave}
      actions={
        <>
          <ChangeNotice change={change} />
          {waits && page !== null && (
            <AskingButton
              variant="primary"
              label={intl.formatMessage({ id: "collaborations.thread.takePart" })}
              busy={change.busy}
              onPress={() => void set(api.account, of, true)}
            />
          )}
          {phase === "ready" && state !== null && <Notice testID="messages-state" text={state} />}
          {group !== undefined ? (
            <PillButton
              variant="primary"
              label={intl.formatMessage({ id: "collaborations.thread.open" })}
              {...linkTo(groupHref(group.id))}
            />
          ) : (
            open &&
            !waits &&
            answer.value.group == null && (
              <AskingButton
                variant="primary"
                label={intl.formatMessage({ id: "collaborations.thread.start" })}
                busy={busy}
                off={phase !== "ready"}
                onPress={() => void start()}
              />
            )
          )}
        </>
      }
    >
      <View ref={top} tabIndex={-1}>
        <Text variant="title" level={1}>
          {intl.formatMessage({ id: "collaborations.thread.title" })}
        </Text>
      </View>
      {page !== null && managesPage(page) && <ActsFor name={page.name} />}
      <Text>{intl.formatMessage({ id: "collaborations.thread.intro" })}</Text>
      {waits && page !== null && (
        <Text testID="take-part">
          {intl.formatMessage({ id: "collaborations.thread.takePartTells" }, { name: of })}
        </Text>
      )}
      {(["own", "other"] as const).map((whose) => {
        const there = people.filter((one) => (one.side === side) === (whose === "own"));
        return (
          <Section key={whose} title={intl.formatMessage({ id: `collaborations.thread.${whose}` })}>
            {there.length === 0 ? (
              <Text tone="muted">{intl.formatMessage({ id: "collaborations.thread.empty" })}</Text>
            ) : (
              <View role="list">
                {there.map((one) => {
                  const mine = one.account === api.account;
                  // For whoever does not hide, their role or an admin decides.
                  const goes =
                    page !== null && (mine ? page.hidden : one.named === true && managesPage(page));
                  return (
                    <Row
                      key={one.account}
                      byline={personByline(one.person, intl, linkTo)}
                      name={name(one)}
                      mine={mine}
                      left={one.left === true}
                      {...(goes && { change, takeOut: () => set(one.account, name(one), false) })}
                    />
                  );
                })}
              </View>
            )}
          </Section>
        );
      })}
      {organisation !== null && page !== null && managesPage(page) && (
        <Colleagues
          api={api}
          organisation={organisation}
          of={of}
          there={people.map(({ account }) => account)}
          waiting={waiting}
          address={address}
          change={change}
          set={(account, who, belongs) => void set(account, who, belongs)}
        />
      )}
      <OpeningState store={store} phase={phase} problem={problem} />
    </ActionScreen>
  );
}

/** Why the messages do not go on here, or `null`. */
function stateOf(
  { open, group, people, side, page }: Shown,
  own: Member | undefined,
  waits: boolean,
  here: boolean,
  failure: GroupFailure | null,
  intl: IntlShape,
): string | null {
  const say = (id: "ownLeft" | "closed" | "waits" | "nobody" | "nobodyYet") =>
    intl.formatMessage(
      { id: `collaborations.thread.${id}` },
      { name: page === null ? "" : isolate(page.name) },
    );
  if (own?.left === true) return say("ownLeft");
  if (page !== null && people.every((one) => one.side !== side)) return say("nobodyYet");
  // Without the organisation in the address the page cannot say for which one they take part.
  if (waits)
    return page === null ? intl.formatMessage({ id: "collaborations.error.notInThread" }) : null;
  if (!open) return say("closed");
  if (here) return null;
  if (group != null) return say("waits");
  if (failure === null) return null;
  return failure.failed === "not_reachable"
    ? say("nobody")
    : whyNotStarted(failure, (account) => account, intl);
}

function Row({
  byline,
  name,
  mine,
  left,
  change,
  takeOut,
}: {
  byline: Parameters<typeof BylineView>[0]["byline"];
  /** What sentences call them. */
  name: string;
  /** Whether it is the own account. */
  mine: boolean;
  left: boolean;
  change?: Change;
  /** Says whether they are out. */
  takeOut?: () => Promise<boolean>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { confirming, ask, cancel, close, trigger } = useConfirmation(change?.failed);
  return (
    <View
      role="listitem"
      testID="thread-person"
      style={{ gap: theme.space.xs, paddingVertical: theme.space.sm }}
    >
      <BylineView byline={byline} />
      {left && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "collaborations.thread.left" })}
        </Text>
      )}
      {takeOut !== undefined &&
        (confirming ? (
          <Confirm
            question={intl.formatMessage(
              { id: mine ? "collaborations.thread.stopConfirm" : "collaborations.thread.takeOut" },
              { name },
            )}
            confirmLabel={intl.formatMessage({
              id: mine ? "collaborations.thread.stop" : "messages.group.remove",
            })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            busy={change?.busy === true}
            inScroll
            onConfirm={async () => {
              if (await takeOut()) close();
            }}
            onCancel={cancel}
          />
        ) : (
          <PillButton
            ref={trigger}
            {...(mine
              ? { label: intl.formatMessage({ id: "collaborations.thread.stop" }) }
              : {
                  label: intl.formatMessage({ id: NAMED_LABELS.removeFromGroup.label }),
                  name: intl.formatMessage({ id: NAMED_LABELS.removeFromGroup.name }, { name }),
                })}
            disabled={change?.busy === true}
            onPress={ask}
          />
        ))}
    </View>
  );
}

/** The members of the organisation, each with the button that adds them. */
function Colleagues({
  api,
  organisation,
  of,
  there,
  waiting,
  address,
  change,
  set,
}: {
  api: AccountApi;
  organisation: string;
  /** The name of the organisation. */
  of: string;
  /** The accounts that belong to the messages. */
  there: readonly string[];
  /** Those that would, but hide the membership and did not say that they take part. */
  waiting: readonly string[];
  /** The address of this page, for those who wait: the hub does not tell them. */
  address: string | null;
  change: Change;
  set: (account: string, name: string, belongs: boolean) => void;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const [members] = useState(
    () =>
      new PagedList(async (cursor) =>
        withNames(api, await api.organisations.readMembers(organisation, cursor)),
      ),
  );
  useEffect(() => void members.load(), [members]);
  return (
    <Section title={intl.formatMessage({ id: "collaborations.thread.members" }, { name: of })}>
      <Text>{intl.formatMessage({ id: "collaborations.thread.rule" })}</Text>
      {address !== null && waiting.some((account) => account !== api.account) && (
        <CopyButton
          text={address}
          copy="collaborations.thread.copyPage"
          share="collaborations.thread.sharePage"
        />
      )}
      <PagedEntries list={members} words={{ ...MEMBER_WORDS, rule: null }} testID="colleagues">
        {({ account, role, byline: read }) => {
          const byline = bylineOf(read, intl, (handle) => linkTo(pageHref(handle, account)));
          const name = isolate(byline.name);
          const hides = waiting.includes(account);
          const button = hides ? NAMED_LABELS.removeFromGroup : NAMED_LABELS.addToGroup;
          return (
            <Panel testID="colleague">
              <BylineView byline={byline} />
              {(hides || there.includes(account)) && (
                <Text variant="caption" tone="muted">
                  {intl.formatMessage({
                    id: hides ? "collaborations.thread.hides" : "collaborations.thread.isIn",
                  })}
                </Text>
              )}
              {/* Nobody adds an owner or admin, or takes one out. */}
              {!there.includes(account) && !(hides && managesPage({ role })) && (
                <AskingButton
                  label={intl.formatMessage({ id: button.label })}
                  name={intl.formatMessage({ id: button.name }, { name })}
                  busy={change.busy}
                  onPress={() => set(account, name, !hides)}
                />
              )}
            </Panel>
          );
        }}
      </PagedEntries>
    </Section>
  );
}
