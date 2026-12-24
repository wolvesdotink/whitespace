import { Checkbox, Panel, PillButton, Text, TextField } from "@whitespace/ui";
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
import { RECEIVE_PATH } from "./routes";
import { SupportersPanel } from "./Supporters";
import { useRead } from "./useRead";

type Shares = {
  readonly name: string;
  readonly isOwner: boolean;
  readonly split: ProjectSplit;
  readonly members: readonly string[];
  readonly names: ReadonlyMap<string, Byline>;
};

/** Every member with this project's split, for the names and for the owner's form. */
async function readShares(api: AccountApi, project: string): Promise<Outcome<Shares>> {
  const [split, page] = await Promise.all([
    api.money.readSplit(project),
    api.projects.read(project),
  ]);
  if (!split.ok) return split;
  if (!page.ok) return page;
  const members: string[] = [];
  let cursor: string | null = null;
  do {
    const some: Awaited<ReturnType<typeof api.projects.readMembers>> =
      await api.projects.readMembers(project, cursor);
    if (!some.ok) return some;
    members.push(...some.value.items.map(({ account }) => account));
    cursor = some.value.nextCursor;
  } while (cursor !== null);
  const names = await bylinesOf(api, members);
  const { name, role } = page.value;
  return {
    ok: true,
    value: { name, isOwner: role === "owner", split: split.value, members, names },
  };
}

/**
 * How the money of a project is divided: every member reads it and accepts
 * their share, and the owner sets it and whether everybody reads who gave.
 */
export function SharesScreen({ api, project }: { api: AccountApi; project: string }) {
  const intl = useIntl();
  const leave = useLeave(`/project/${project}`);
  const { announcer } = storesFor(api);
  const [answer, again] = useRead(
    useCallback(() => readShares(api, project), [api, project]),
    false,
  );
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
    <Text variant="title" level={1}>
      {intl.formatMessage({ id: "money.shares.title" })}
    </Text>
  );
  if (!answer?.ok) {
    const action = {
      label: intl.formatMessage({ id: "common.tryAgain" }),
      onPress: () => void again(),
    };
    return (
      <ActionScreen testID="shares" back={leave}>
        {title}
        <Panel>
          {answer === null ? (
            <Text tone="muted" aria-live="polite">
              {intl.formatMessage({ id: "money.shares.reading" })}
            </Text>
          ) : (
            <ProblemNotice problem={answer.problem} action={action} />
          )}
        </Panel>
      </ActionScreen>
    );
  }
  const { name, isOwner, split, members, names } = answer.value;
  const own = split.shares.find(({ member }) => member === api.account);
  return (
    <ActionScreen testID="shares" back={leave}>
      {title}
      <Panel gap="lg">
        <Text tone="muted">
          {intl.formatMessage({ id: "money.shares.intro" }, { name: isolate(name) })}
        </Text>
        {split.held && <Text>{intl.formatMessage({ id: "money.shares.held" })}</Text>}
        <View ref={divided} tabIndex={-1}>
          <DividedPart divided={{ ...split, names }} />
        </View>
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
          receive={failed?.problem.kind === "payment" && failed.problem.code === "receive_first"}
          onAccept={() =>
            void change(
              "accept",
              api.money.acceptShare(project, { share: own.share, of: split.of }),
            )
          }
        >
          {notice("accept")}
        </OwnShare>
      )}
      {!own && failed?.of === "accept" && <Panel>{notice("accept")}</Panel>}
      {isOwner && (
        <SharesForm
          {...{ split, members, names, asking }}
          onSave={(wish) => void change("save", api.money.declareSplit(project, wish))}
        >
          {notice("save")}
        </SharesForm>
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
  receive,
  onAccept,
  children,
}: {
  part: string;
  /** Whether the fund is paid to them too, so that nothing of theirs can go to it. */
  isOwner: boolean;
  accepted: boolean;
  asking: boolean;
  /** Whether they have to set up receiving money first. */
  receive: boolean;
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
      {receive && (
        <PillButton
          label={intl.formatMessage({ id: "money.receive.title" })}
          {...linkTo(RECEIVE_PATH)}
        />
      )}
      {!accepted && (
        <PillButton
          variant="primary"
          label={intl.formatMessage({ id: "money.shares.accept" })}
          disabled={asking}
          onPress={onAccept}
        />
      )}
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
