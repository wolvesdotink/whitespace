import { Checkbox, Panel, PillButton, Text, TextField } from "@whitespace/ui";
import type { Href } from "expo-router";
import { useCallback, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { useLinkTo } from "../navigation/useLinkTo";
import { nameOf } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import type { AccountApi, Outcome } from "../session/controller";
import type { Problem } from "../session/problems";
import { type Byline, bylinesOf, storesFor } from "../state/accountStores";
import type { ProjectSplit } from "./api";
import { DividedPart, partOf } from "./Divided";
import { FundForms, FundPart } from "./Fund";
import { GoalPanel } from "./GoalPanel";
import { NewDevice, useNewUntil } from "./NewDevice";
import { organisationMoneyHref, RECEIVE_PATH } from "./routes";
import { SupportersPanel } from "./Supporters";
import { useRead } from "./useRead";

type Shares = {
  readonly name: string;
  readonly isOwner: boolean;
  /** Whether people can give to it now, as far as its page says. */
  readonly isOpen: boolean;
  readonly split: ProjectSplit;
  readonly members: readonly string[];
  readonly names: ReadonlyMap<string, Byline>;
};

/** Whose share it is and who asks: the account, or an organisation that it owns. */
const actingFor = (api: AccountApi, organisation: string | undefined) =>
  organisation === undefined
    ? { account: api.account, money: api.money, projects: api.projects }
    : {
        account: organisation,
        money: api.money.splitOf(organisation),
        projects: api.projectsOf(organisation),
      };

/** Every member with this project's split, for the names and for the owner's form. */
async function readShares(
  api: AccountApi,
  { account, money, projects }: ReturnType<typeof actingFor>,
  project: string,
): Promise<Outcome<Shares>> {
  const [split, page] = await Promise.all([money.readSplit(project), projects.read(project)]);
  if (!split.ok) return split;
  if (!page.ok) return page;
  const members: string[] = [];
  let cursor: string | null = null;
  do {
    const some: Awaited<ReturnType<typeof projects.readMembers>> = await projects.readMembers(
      project,
      cursor,
    );
    if (!some.ok) return some;
    members.push(...some.value.items.map(({ account }) => account));
    cursor = some.value.nextCursor;
  } while (cursor !== null);
  const names = await bylinesOf(api, members);
  if (account !== api.account && names.get(account)?.kind !== "organisation") {
    // Without a public page only its members read its name, and the reader is one.
    const own = await api.organisations.read(account);
    if (own.ok) {
      const { name, website, picture } = own.value;
      names.set(account, { kind: "organisation", id: account, name, website, picture });
    }
  }
  const { name, role, isPrivate, archived } = page.value;
  const isOpen = !isPrivate && !archived;
  return {
    ok: true,
    value: { name, isOwner: role === "owner", isOpen, split: split.value, members, names },
  };
}

/**
 * How the money of a project is divided: every member reads it and accepts
 * their share, and the owner sets it and whether everybody reads who gave.
 * Below stands what the project collects money for.
 * With an `organisation`, its owners do that for it.
 */
export function SharesScreen({
  api,
  project,
  organisation,
}: {
  api: AccountApi;
  project: string;
  organisation?: string | undefined;
}) {
  const intl = useIntl();
  const leave = useLeave(
    organisation === undefined ? `/project/${project}` : `/organisation-projects/${organisation}`,
  );
  const [acting] = useState(() => actingFor(api, organisation));
  const { money } = acting;
  const [raising] = useState(() => money.raisingOf(project));
  const { announcer } = storesFor(api);
  const newUntil = useNewUntil(api);
  const [answer, again] = useRead(
    useCallback(() => readShares(api, acting, project), [api, acting, project]),
    false,
  );
  // The last shares that arrived. A read that fails keeps them, and with them
  // what somebody wrote in the forms.
  const [page, setPage] = useState<Shares | null>(null);
  const [seen, setSeen] = useState(answer);
  if (answer !== seen) {
    setSeen(answer);
    if (answer?.ok) setPage(answer.value);
  }
  const [asking, setAsking] = useState(false);
  const [failed, setFailed] = useState<{ of: "accept" | "save"; problem: Problem } | null>(null);
  const divided = useRef<FocusTarget>(null);
  const change = async (of: "accept" | "save", request: Promise<Outcome<ProjectSplit>>) => {
    setAsking(true);
    setFailed(null);
    const changed = await request;
    // Also after a refusal: who belongs to the project or what the share is may have changed.
    await again();
    setAsking(false);
    if (!changed.ok) return setFailed({ of, problem: changed.problem });
    announcer.say(of === "accept" ? "money.shares.acceptedDone" : "money.shares.saved");
    // The button to accept is gone, and what changed stands here.
    focus(divided.current);
  };
  const notice = (of: "accept" | "save") =>
    failed?.of === of && <ProblemNotice problem={failed.problem} testID={`${of}-problem`} />;
  const title = (
    <Text variant="headline" level={1}>
      {intl.formatMessage({ id: "money.shares.title" })}
    </Text>
  );
  const action = {
    label: intl.formatMessage({ id: "common.tryAgain" }),
    onPress: () => void again(),
  };
  const unread = answer?.ok === false && (
    <ProblemNotice problem={answer.problem} action={action} testID="unread" />
  );
  if (page === null) {
    return (
      <ActionScreen testID="shares" back={leave}>
        {title}
        <Panel>
          {unread || (
            <Text tone="muted" aria-live="polite">
              {intl.formatMessage({ id: "money.shares.reading" })}
            </Text>
          )}
        </Panel>
      </ActionScreen>
    );
  }
  const { name, isOwner, isOpen, split, members, names } = page;
  const own = split.shares.find(({ member }) => member === acting.account);
  return (
    <ActionScreen testID="shares" back={leave}>
      {title}
      {unread && <Panel>{unread}</Panel>}
      <Panel gap="lg">
        <Text tone="muted">
          {intl.formatMessage({ id: "money.shares.intro" }, { name: isolate(name) })}
        </Text>
        {organisation !== undefined && (
          <Text>
            {intl.formatMessage(
              { id: "money.organisation.you" },
              { name: isolate(nameOf(names.get(organisation) ?? { kind: "unknown" }, intl)) },
            )}
          </Text>
        )}
        {split.held && <Text>{intl.formatMessage({ id: "money.shares.held" })}</Text>}
        <View ref={divided} tabIndex={-1}>
          <DividedPart divided={{ ...split, names }} />
        </View>
        {!isOwner && <FundPart record={split.fund_record} />}
        {split.purpose_missing && <Text>{intl.formatMessage({ id: "money.fund.missing" })}</Text>}
        <Text>
          {intl.formatMessage({
            id: split.hidden ? "money.shares.isHidden" : "money.shares.isShown",
          })}
        </Text>
      </Panel>
      {own && (
        <OwnShare
          key={`${own.share} of ${split.of}`}
          part={partOf(intl, own.share, split.of)}
          isOwner={isOwner}
          accepted={own.accepted}
          asking={asking}
          newUntil={newUntil}
          receive={
            failed?.problem.kind === "payment" && failed.problem.code === "receive_first"
              ? organisation === undefined
                ? RECEIVE_PATH
                : organisationMoneyHref(organisation)
              : null
          }
          onAccept={() =>
            void change("accept", money.acceptShare(project, { share: own.share, of: split.of }))
          }
        >
          {notice("accept")}
        </OwnShare>
      )}
      {!own && failed?.of === "accept" && <Panel>{notice("accept")}</Panel>}
      {isOwner && newUntil !== null && (
        <Panel gap="lg" testID="shares-wait">
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "money.shares.set" })}
          </Text>
          <NewDevice until={newUntil} />
        </Panel>
      )}
      {isOwner && newUntil === null && (
        <SharesForm
          {...{ split, members, names, asking }}
          onSave={(wish) => void change("save", money.declareSplit(project, wish))}
        >
          {notice("save")}
        </SharesForm>
      )}
      {isOwner && (
        <FundForms
          {...{ api, money, project }}
          record={split.fund_record}
          again={async (sent) => {
            const now = await again();
            if (now.ok) return now.value.split.fund_record;
            if (sent.ok) {
              setPage((last) => {
                if (last === null) return null;
                const purpose_missing = last.split.purpose_missing && sent.value.purpose === "";
                return {
                  ...last,
                  split: { ...last.split, fund_record: sent.value, purpose_missing },
                };
              });
            }
            return null;
          }}
        />
      )}
      {/* The hub tells the sums to no organisation that is only a member. */}
      {(isOwner || organisation === undefined) && (
        <GoalPanel api={raising} of="project" able={isOpen} isOwner={isOwner} />
      )}
      {isOwner && split.supporters_shown != null && (
        <SupportersPanel
          {...{ api, again }}
          of={project}
          kind="project"
          shown={split.supporters_shown}
        />
      )}
    </ActionScreen>
  );
}

/** What the reader is to get, and their yes to it. */
function OwnShare({
  part,
  isOwner,
  accepted,
  asking,
  newUntil,
  receive,
  onAccept,
  children,
}: {
  part: string;
  /** Whether the fund is paid to them too, so that nothing of theirs can go to it. */
  isOwner: boolean;
  accepted: boolean;
  asking: boolean;
  newUntil: number | null;
  /** Where they set up receiving money, if they have to do that first. */
  receive: Href | null;
  onAccept: () => void;
  children: React.ReactNode;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  return (
    <Panel gap="lg" testID="own-share">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "money.shares.own" })}
      </Text>
      <Text>
        {intl.formatMessage(
          { id: accepted ? "money.shares.accepted" : "money.shares.offered" },
          { part },
        )}
      </Text>
      <Text>
        {intl.formatMessage({ id: isOwner ? "money.shares.ownerWaits" : "money.shares.waits" })}
      </Text>
      {children}
      {receive !== null && (
        <PillButton
          label={intl.formatMessage({ id: "money.receive.title" })}
          {...linkTo(receive)}
        />
      )}
      {!accepted &&
        (newUntil !== null ? (
          <NewDevice until={newUntil} />
        ) : (
          <PillButton
            variant="primary"
            label={intl.formatMessage({ id: "money.shares.accept" })}
            disabled={asking}
            onPress={onAccept}
          />
        ))}
    </Panel>
  );
}

/** The key of the fund among the fields, which no account has. */
const FUND = "fund";

/** The number in a field, 0 for an empty one, or `null` for what the hub does not take. */
function shareIn(text: string): number | null {
  if (!/^\s*\d{0,5}\s*$/.test(text)) return null;
  return Number(text) <= 10_000 ? Number(text) : null;
}

/** The owner gives each member and the fund a number, whose part of the sum is theirs. */
function SharesForm({
  split,
  members,
  names,
  asking,
  onSave,
  children,
}: Pick<Shares, "split" | "members" | "names"> & {
  asking: boolean;
  onSave: (wish: {
    fund: number;
    shares: { member: string; share: number }[];
    hidden: boolean;
  }) => void;
  children: React.ReactNode;
}) {
  const intl = useIntl();
  const [texts, setTexts] = useState<Readonly<Record<string, string>>>(() => ({
    [FUND]: `${split.fund || ""}`,
    ...Object.fromEntries(split.shares.map(({ member, share }) => [member ?? "", `${share}`])),
  }));
  const [hidden, setHidden] = useState(split.hidden);
  const fields = [...members, FUND].map((id) => ({ id, share: shareIn(texts[id] ?? "") }));
  const of = fields.reduce((sum, { share }) => sum + (share ?? 0), 0);
  const wrong = fields.some(({ share }) => share === null);
  return (
    <Panel gap="lg" testID="shares-form">
      <Text variant="title" level={2}>
        {intl.formatMessage({ id: "money.shares.set" })}
      </Text>
      <Text>{intl.formatMessage({ id: "money.shares.setMeans" })}</Text>
      {fields.map(({ id, share }) => (
        <TextField
          key={id}
          testID={`share-${id}`}
          label={
            id === FUND
              ? intl.formatMessage({ id: "money.project.theFund" })
              : nameOf(names.get(id) ?? { kind: "unknown" }, intl)
          }
          value={texts[id] ?? ""}
          onChangeText={(text) => setTexts({ ...texts, [id]: text })}
          inputMode="numeric"
          autoComplete="off"
          {...(share !== null &&
            share > 0 &&
            !wrong && {
              hint: intl.formatMessage(
                { id: "money.shares.part" },
                { part: partOf(intl, share, of) },
              ),
            })}
          {...(share === null && { error: intl.formatMessage({ id: "money.shares.wrong" }) })}
          disabled={asking}
        />
      ))}
      <Checkbox
        label={intl.formatMessage({ id: "money.shares.hide" })}
        checked={hidden}
        onChange={setHidden}
        disabled={asking}
      />
      <Text>{intl.formatMessage({ id: "money.shares.fromNow" })}</Text>
      {children}
      <PillButton
        variant="primary"
        label={intl.formatMessage({ id: "money.shares.save" })}
        disabled={asking || wrong || of === 0}
        onPress={() => {
          const shares = fields.flatMap(({ id, share }) =>
            id !== FUND && share ? [{ member: id, share }] : [],
          );
          const fund = fields.find(({ id }) => id === FUND)?.share ?? 0;
          onSave({ fund, shares, hidden });
        }}
      />
    </Panel>
  );
}
