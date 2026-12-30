import { Panel, PillButton, Text } from "@whitespace/ui";
import { useRouter } from "expo-router";
import { type ReactNode, useCallback } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { legalHref } from "../legal/routes";
import { useRead, useReadOnReturn } from "../money/useRead";
import { useLinkTo } from "../navigation/useLinkTo";
import { useLeave } from "../people/useLeave";
import type { AccountApi } from "../session/controller";
import { dateOf } from "../statements/sentences";
import { SignersCameBack, SignersGone, WithOther } from "./ActsFor";
import type { PartDraft } from "./api";
import { FiguresOfPart } from "./FiguresOfPart";
import { isPayable, MoneyOfPart } from "./MoneyOfPart";
import { ObjectionOfPart } from "./ObjectionOfPart";
import { PartnershipPage } from "./PartnershipPage";
import { PayerSetUp } from "./PayerSetUp";
import { isApproved, isLate, isOtherDeleted, isThere, type PartShown, readParts } from "./parts";
import { draftHref, newDraftHref, objectionHref, requestsPath } from "./routes";
import { whoOf } from "./TermsScreen";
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
  paidFor = null,
}: {
  api: AccountApi;
  request: string;
  /** For which organisation the account acts, if it is not a side itself. */
  organisation?: string | null;
  /** The place of the part that the browser comes back from paying for, or a month of the partnership. */
  paidFor?: number | "month" | null;
}) {
  const intl = useIntl();
  const router = useRouter();
  const linkTo = useLinkTo();
  const leave = useLeave(requestsPath(organisation));
  const [answer, again] = useRead(
    useCallback(() => readParts(api, request, organisation), [api, request, organisation]),
  );
  // Whoever comes back from the form reads what became of the part.
  useReadOnReturn(again);
  const read = answer?.ok ? answer.value : null;
  if (read !== null && read.partnership !== null)
    return (
      <PartnershipPage
        {...{ api, request, organisation, read, again, leave }}
        partnership={read.partnership}
        isBack={paidFor === "month"}
      />
    );
  return (
    <ActionScreen testID="parts" back={leave}>
      <Text variant="headline" level={1}>
        {/* Until the answer is there, it can be a partnership. */}
        {intl.formatMessage({
          id: read === null ? "collaborations.title" : "collaborations.parts.title",
        })}
      </Text>
      {answer === null && (
        <Text tone="muted" aria-live="polite">
          {intl.formatMessage({ id: "collaborations.parts.loading" })}
        </Text>
      )}
      {answer?.ok === false && (
        <ProblemNotice
          problem={answer.problem}
          action={
            answer.problem.kind === "collaboration" && answer.problem.code === "signers_gone"
              ? {
                  label: intl.formatMessage({ id: "legal.contact" }),
                  onPress: () => router.push(legalHref("contact")),
                }
              : {
                  label: intl.formatMessage({ id: "common.tryAgain" }),
                  onPress: () => void again(),
                }
          }
        />
      )}
      {read !== null && (
        <>
          <WithOther shown={read.shown} />
          <SignersGone {...{ read, request, organisation }} />
          <SignersCameBack read={read} />
          {read.holds === null && (
            <Text>{intl.formatMessage({ id: "collaborations.terms.holdsNothing" })}</Text>
          )}
          {organisation !== null && read.parts.some((part) => isPayable(read, part)) && (
            <PayerSetUp
              {...{ api, organisation }}
              own={read.shown.own}
              isOwner={read.shown.isOwner}
            />
          )}
          {read.parts.map((part) => {
            const isHidden = read.shown.removed || (!part.isOwn && !isThere(read.shown));
            return (
              <Part
                key={part.at}
                shown={part}
                number={read.parts.length > 1 ? part.at + 1 : null}
                who={whoOf(read.shown, intl, "collaborations.terms.nobody")}
                isHidden={isHidden}
                read={(draft) => linkTo(draftHref(request, draft, organisation))}
                figures={(other) => (
                  <FiguresOfPart
                    {...{ api, request, organisation, other, again }}
                    shown={part}
                    isOver={read.shown.removed || read.isUnproven || !isThere(read.shown)}
                  />
                )}
                {...(!read.shown.removed &&
                  !read.isUnproven && {
                    write: linkTo(newDraftHref(request, part.at, organisation)),
                  })}
                money={(other) => (
                  <MoneyOfPart
                    {...{ api, request, organisation, read, other, isHidden, again }}
                    shown={part}
                    isBack={part.at === paidFor}
                  />
                )}
                objection={(other) => (
                  <ObjectionOfPart
                    shown={part}
                    own={read.shown.own}
                    other={other}
                    gone={isOtherDeleted(read)}
                    number={read.parts.length > 1 ? part.at + 1 : null}
                    write={linkTo(objectionHref(request, part.key ?? "", organisation))}
                  />
                )}
              />
            );
          })}
        </>
      )}
    </ActionScreen>
  );
}

function Part({
  shown,
  number,
  who,
  isHidden,
  read,
  write,
  figures,
  money,
  objection,
}: {
  shown: PartShown;
  /** Its number, `null` for the only one. */
  number: number | null;
  who: Who;
  /** Whether a part without a draft can have one that the hub does not show. */
  isHidden: boolean;
  /** Opens the page of a draft. */
  read: (draft: string) => ReturnType<ReturnType<typeof useLinkTo>>;
  /** Opens the form for a draft. Absent while nobody may submit or publish one. */
  write?: ReturnType<ReturnType<typeof useLinkTo>>;
  /** What the page says of its likes and views to whoever reads beside the other side of that name. */
  figures: (other: string) => ReactNode;
  /** What the page says of its price to whoever reads beside the other side of that name. */
  money: (other: string) => ReactNode;
  /** What the page says of an objection to it to whoever reads beside the other side of that name. */
  objection: (other: string) => ReactNode;
}) {
  const intl = useIntl();
  const { part, payment, isOwn, money: stage, drafts } = shown;
  const name = who(part.by === "first" ? "second" : "first") ?? who(part.by) ?? "";
  const [draft] = drafts;
  // Before the payment nobody begins, nobody goes on while the payer's bank asks
  // for the money or staff decide about it, and once it went back the part is over.
  const isStopped =
    stage === "not_paid" || stage === "disputed" || stage === "objected" || stage === "returned";
  // Its money left, or no draft can come in time any more.
  const isDone = stage === "released" || (stage === "paid" && isLate(shown));
  const mayWrite =
    isOwn &&
    !isStopped &&
    !isDone &&
    (draft === undefined || (draft.answer ?? null) !== null) &&
    !draft?.live_at;
  return (
    <Panel testID="part">
      {number !== null && (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "collaborations.write.part" }, { number })}
        </Text>
      )}
      <PartWords {...{ part, payment, who }} />
      {money(name)}
      {objection(name)}
      {draft === undefined ? (
        !isHidden &&
        !isStopped &&
        !isDone && (
          <Text testID="part-state">
            {intl.formatMessage(
              { id: "collaborations.parts.noDraft" },
              { by: isOwn ? "you" : "other", who: name },
            )}
          </Text>
        )
      ) : (
        <>
          {stage !== "returned" && <DraftState {...{ draft, isOwn }} who={name} />}
          {figures(name)}
          <PillButton
            {...(isOwn && !isStopped && write !== undefined && isApproved(draft)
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
  draft: { answer, answer_by, answered_at, note, live_at, gone_at },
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
      <View testID="part-state">
        <Text>
          {intl.formatMessage({ id: "collaborations.parts.live" }, { date: dateOf(live_at) })}
        </Text>
        {gone_at != null && (
          <Text>
            {intl.formatMessage({ id: "collaborations.parts.gone" }, { date: dateOf(gone_at) })}
          </Text>
        )}
      </View>
    );
  const said = { by, who, date: dateOf(answered_at ?? answer_by) };
  if (answer === "objected")
    return (
      <Text testID="part-state">
        {intl.formatMessage({ id: "collaborations.parts.objected" }, said)}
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
