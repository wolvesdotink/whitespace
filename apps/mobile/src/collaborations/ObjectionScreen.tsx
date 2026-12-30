import { Panel, Text, TextField } from "@whitespace/ui";
import { useCallback, useRef } from "react";
import { useIntl } from "react-intl";
import { ActionScreen } from "../components/ActionScreen";
import { ProblemNotice } from "../components/ProblemNotice";
import { useFormGuard } from "../compose/UnloadGuard";
import { isolate } from "../i18n/isolate";
import { FormButtons } from "../members/form";
import { ChangeNotice, useChange, useEntered } from "../members/useChange";
import { useRead } from "../money/useRead";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { useLeave } from "../people/useLeave";
import { type AccountApi, constructText } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import { dateOf } from "../statements/sentences";
import { ActsFor, SignersCameBack } from "./ActsFor";
import { Said } from "./ObjectionOfPart";
import { monthName } from "./PartnershipPage";
import {
  isOtherDeleted,
  type MonthShown,
  mayAnswer,
  mayObject,
  type PartShown,
  type PartsShown,
  readParts,
} from "./parts";
import { partsPath } from "./routes";
import { whoOf } from "./TermsScreen";
import { PartWords } from "./TermsText";
import { isTooLong, LIMITS } from "./termsDraft";

type Props = {
  api: AccountApi;
  request: string;
  /** What the hub calls the part, in hex. */
  part: string;
  organisation: string | null;
};

/** Why the side that reads can write nothing about the part now, in the words of the hub, or `null`. */
function refusalOf(part: PartShown | MonthShown | undefined): Problem | null {
  if (part === undefined) return { kind: "collaboration", code: "part_not_found" };
  if (part.isOwn ? mayAnswer(part) : part.objection === null && mayObject(part)) return null;
  if (part.objection !== null) return { kind: "collaboration", code: "objection_closed" };
  const code = part.isOwn ? "objection_not_found" : "cannot_object";
  return { kind: "collaboration", code };
}

/**
 * Writes the one text of a side about a paid part or month: the objection of the side
 * that paid, or the answer of the side that delivers.
 */
export function ObjectionScreen({ api, request, part: key, organisation }: Props) {
  const intl = useIntl();
  const leave = useLeave(partsPath(request, organisation));
  const [answer, again] = useRead(
    useCallback(() => readParts(api, request, organisation), [api, request, organisation]),
    false,
  );
  const change = useChange(again);
  const [text, setText] = useEntered(change, "");
  const { confirming, ask, cancel, trigger } = useConfirmation(change.failed);
  const letGo = useFormGuard(text !== "");
  // What the person wrote stays on the page also if the hub refuses it, or cannot be read again.
  const last = useRef<PartsShown>(null);
  if (answer?.ok) last.current = answer.value;
  const isKept = text !== "" || change.failed !== null;
  const now = answer?.ok ? answer.value : isKept ? last.current : null;
  const paid = [...(now?.parts ?? []), ...(now?.partnership?.months ?? [])];
  const part = paid.find((one) => one.key === key);
  const of = part !== undefined && "month" in part ? "month" : "part";
  const problem = answer?.ok === false ? answer.problem : refusalOf(part);
  const isAnswer = part?.isOwn === true;
  const title =
    part === undefined
      ? intl.formatMessage({ id: "collaborations.objection.title" })
      : intl.formatMessage(
          { id: isAnswer ? "collaborations.objection.answer" : "collaborations.objection.object" },
          { of },
        );
  if (now === null || part === undefined || (problem !== null && !isKept))
    return (
      <ActionScreen testID="objection" back={leave}>
        <Text variant="headline" level={1}>
          {title}
        </Text>
        {answer === null || problem === null ? (
          <Text tone="muted" aria-live="polite">
            {intl.formatMessage({ id: "collaborations.parts.loading" })}
          </Text>
        ) : (
          <ProblemNotice
            problem={problem}
            {...(!answer.ok && {
              action: {
                label: intl.formatMessage({ id: "common.tryAgain" }),
                onPress: () => void again(),
              },
            })}
          />
        )}
      </ActionScreen>
    );
  const { shown } = now;
  const who = whoOf(shown, intl, "collaborations.terms.nobody");
  const other = who(shown.side === "first" ? "second" : "first") ?? "";
  const payer = isolate(shown.own ?? "");
  const { objection } = part;
  // The hub hides the drafts of a request that was removed, also of a part that is live.
  const isDraft = of === "part" && part.objectUntil === null && part.drafts[0]?.live_at == null;
  const words = constructText(text);
  const side = api.collaborations.of(organisation);
  const send = () =>
    void change.run(
      () =>
        isAnswer
          ? side.answerObjection(request, key, words)
          : side.objectToPart(request, key, words),
      () => {
        storesFor(api).announcer.say(
          isAnswer ? "collaborations.objection.answerSaid" : "collaborations.objection.objectSaid",
        );
        letGo();
        leave();
      },
    );
  const label = intl.formatMessage({
    id: isAnswer ? "collaborations.objection.sendAnswer" : "collaborations.objection.send",
  });
  const most = intl.formatMessage(
    { id: "collaborations.write.tooLong" },
    { most: LIMITS.objection },
  );
  const gone = isOtherDeleted(now);
  const question = [
    intl.formatMessage({ id: "collaborations.objection.final" }, { who: other, gone }),
    isAnswer
      ? intl.formatMessage(
          { id: "collaborations.objection.meansAnswer" },
          { who: other, date: dateOf(objection?.decide_by ?? 0) },
        )
      : intl.formatMessage({ id: "collaborations.objection.means" }, { who: other, payer, gone }),
    ...(isAnswer || !isDraft
      ? []
      : [intl.formatMessage({ id: "collaborations.objection.meansDraft" }, { who: other })]),
    intl.formatMessage({ id: "collaborations.objection.court" }),
  ];
  return (
    <ActionScreen
      testID="objection"
      back={leave}
      {...(change.failed !== null && { actions: <ChangeNotice change={change} /> })}
    >
      <Text variant="headline" level={1}>
        {title}
      </Text>
      {shown.own !== null && <ActsFor name={shown.own} />}
      <SignersCameBack read={now} />
      <Panel>
        {"month" in part ? (
          <Text variant="label">{monthName(intl, part.month)}</Text>
        ) : (
          <PartWords {...{ part: part.part, payment: part.payment, who }} />
        )}
      </Panel>
      {isAnswer && objection !== null && (
        <Said
          of={of}
          who={other}
          says={intl.formatMessage(
            { id: "collaborations.objection.objected" },
            { of, by: "other", who: other, date: dateOf(objection.objected_at) },
          )}
          text={objection.text ?? null}
        />
      )}
      <TextField
        testID="objection-text"
        label={intl.formatMessage({
          id: isAnswer ? "collaborations.objection.yourAnswer" : "collaborations.objection.why",
        })}
        value={text}
        onChangeText={setText}
        multiline
        {...(isTooLong(text, LIMITS.objection) ? { error: most } : { hint: most })}
        disabled={change.busy || confirming}
      />
      {confirming ? (
        <Confirm
          question={question.join("\n\n")}
          confirmLabel={label}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          onConfirm={send}
          onCancel={cancel}
          busy={change.busy}
          inScroll
        />
      ) : (
        <FormButtons
          {...{ label, change, trigger }}
          send={ask}
          cancel={leave}
          ready={words !== "" && !isTooLong(text, LIMITS.objection)}
        />
      )}
    </ActionScreen>
  );
}
