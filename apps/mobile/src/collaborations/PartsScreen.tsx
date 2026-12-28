import { Panel, PillButton, Text } from "@whitespace/ui";
import { useFocusEffect } from "expo-router";
import { type ReactNode, useCallback, useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useRead } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { BylineView } from "../page/Timeline";
import { personByline } from "../people/PeopleList";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { dateOf } from "../statements/sentences";
import { ActsFor } from "./ActsFor";
import type { PartDraft } from "./api";
import { FiguresOfPart } from "./FiguresOfPart";
import { isApproved, type PartShown, readParts } from "./parts";
import { draftHref, newDraftHref, requestsPath } from "./routes";
import { type Shown, whoOf } from "./TermsScreen";
import { PartWords, type Who } from "./TermsText";

/**
 * The parts of the terms that hold: what each shows and until when, and what
 * became of its newest draft. Whoever delivers a part writes its draft from
 * here.
 */
export function PartsScreen({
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
  const leave = useLeave(requestsPath(organisation));
  const [answer, again] = useRead(
    useCallback(() => readParts(api, request, organisation), [api, request, organisation]),
  );
  // Whoever comes back from the form reads what became of the part.
  const opened = useRef(false);
  useFocusEffect(
    useCallback(() => {
      if (opened.current) void again();
      opened.current = true;
    }, [again]),
  );
  const read = answer?.ok ? answer.value : null;
  return (
    <ActionScreen testID="parts" back={leave}>
      <Text variant="title" level={1}>
        {intl.formatMessage({ id: "collaborations.parts.title" })}
      </Text>
      {answer === null && (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "collaborations.parts.loading" })}
        </Text>
      )}
      {answer?.ok === false && (
        <ProblemNotice
          problem={answer.problem}
          action={{
            label: intl.formatMessage({ id: "common.tryAgain" }),
            onPress: () => void again(),
          }}
        />
      )}
      {read !== null && (
        <>
          {read.shown.own !== null && <ActsFor name={read.shown.own} />}
          {read.shown.other !== null && (
            <View>
              <Text variant="caption" tone="muted">
                {intl.formatMessage({ id: "collaborations.terms.with" })}
              </Text>
              <BylineView byline={personByline(read.shown.other, intl, linkTo)} />
            </View>
          )}
          {read.shown.removed && (
            <Text>{intl.formatMessage({ id: "collaborations.removed" })}</Text>
          )}
          {read.holds === null && (
            <Text>{intl.formatMessage({ id: "collaborations.terms.holdsNothing" })}</Text>
          )}
          {read.parts.map((part) => (
            <Part
              key={part.at}
              shown={part}
              who={whoOf(read.shown, intl, "collaborations.terms.nobody")}
              isHidden={read.shown.removed || (!part.isOwn && !isThere(read.shown))}
              read={(draft) => linkTo(draftHref(request, draft, organisation))}
              figures={(other) => (
                <FiguresOfPart
                  {...{ api, request, organisation, other, again }}
                  shown={part}
                  isOver={read.shown.removed || !isThere(read.shown)}
                />
              )}
              {...(!read.shown.removed && {
                write: linkTo(newDraftHref(request, part.at, organisation)),
              })}
            />
          ))}
        </>
      )}
    </ActionScreen>
  );
}

/** Whether the other side has a name. The hub hides the drafts of an account that is gone. */
const isThere = ({ other }: Shown) =>
  other !== null && (other.page?.name != null || other.byline.kind === "profile");

function Part({
  shown: { part, payment, isOwn, drafts },
  who,
  isHidden,
  read,
  write,
  figures,
}: {
  shown: PartShown;
  who: Who;
  /** Whether a part without a draft can have one that the hub does not show. */
  isHidden: boolean;
  /** Opens the page of a draft. */
  read: (draft: string) => ReturnType<ReturnType<typeof useLinkTo>>;
  /** Opens the form for a draft. */
  write?: ReturnType<ReturnType<typeof useLinkTo>>;
  /** What the page says of its likes and views to whoever reads beside the other side of that name. */
  figures: (other: string) => ReactNode;
}) {
  const intl = useIntl();
  const name = who(part.by === "first" ? "second" : "first") ?? who(part.by) ?? "";
  const [draft] = drafts;
  const mayWrite =
    isOwn && (draft === undefined || (draft.answer ?? null) !== null) && !draft?.live_at;
  return (
    <Panel testID="part">
      <PartWords {...{ part, payment, who }} />
      {draft === undefined ? (
        !isHidden && (
          <Text testID="part-state">
            {intl.formatMessage(
              { id: "collaborations.parts.noDraft" },
              { by: isOwn ? "you" : "other", who: name },
            )}
          </Text>
        )
      ) : (
        <>
          <DraftState {...{ draft, isOwn }} who={name} />
          {figures(name)}
          <PillButton
            {...(isOwn && isApproved(draft)
              ? {
                  variant: "primary",
                  label: intl.formatMessage({ id: "collaborations.parts.publish" }),
                }
              : { label: intl.formatMessage({ id: "collaborations.parts.read" }) })}
            {...read(draft.id)}
          />
        </>
      )}
      {mayWrite && write !== undefined && (
        <PillButton
          label={intl.formatMessage({
            id:
              draft === undefined
                ? "collaborations.parts.write"
                : "collaborations.parts.writeAnother",
          })}
          {...write}
        />
      )}
    </Panel>
  );
}

/** What became of a draft: whose answer it waits for, or what the answer was. */
export function DraftState({
  draft: { answer, answer_by, answered_at, note, live_at },
  isOwn,
  who,
}: {
  draft: PartDraft;
  /** Whether the reader submitted it. */
  isOwn: boolean;
  /** The other side. */
  who: string;
}) {
  const intl = useIntl();
  const by = isOwn ? "other" : "you";
  // The hub counts silence as a yes a little later, and not from a side that cannot answer.
  const isOver = answer_by * 1000 <= Date.now();
  if (live_at != null)
    return (
      <Text testID="part-state">
        {intl.formatMessage({ id: "collaborations.parts.live" }, { date: dateOf(live_at) })}
      </Text>
    );
  if (answer == null)
    return (
      <Text testID="part-state">
        {intl.formatMessage(
          { id: isOver ? "collaborations.parts.overdue" : "collaborations.parts.waits" },
          { by, who, date: dateOf(answer_by) },
        )}
      </Text>
    );
  const said = { by, who, date: dateOf(answered_at ?? answer_by) };
  return (
    <View testID="part-state">
      <Text>
        {intl.formatMessage(
          {
            id:
              answer === "approved"
                ? "collaborations.parts.approved"
                : answer === "approved_by_silence"
                  ? "collaborations.parts.approvedBySilence"
                  : "collaborations.parts.changes",
          },
          said,
        )}
      </Text>
      {note != null && <Text>{note}</Text>}
    </View>
  );
}
