import { PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus, refocus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { isolate } from "../i18n/isolate";
import { euros } from "../money/amount";
import { leaveToPay } from "../money/leaveFor";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { useLatest } from "../page/LikeControl";
import type { AccountApi } from "../session/controller";
import type { Problem } from "../session/problems";
import { canBePaid, isHeldByDraft, isLate, type PartShown, type PartsShown } from "./parts";
import { dateOf } from "./TermsText";
import { today } from "./termsDraft";

/** From how many days before its last day the hub takes the money for a part, there `PAY_AHEAD` too. */
const PAY_AHEAD = 45;

/** Whether the side that reads can pay for the part today. An owner does it for the organisation. */
export const isPayable = (read: PartsShown, { part, money, isOwn }: PartShown) =>
  money === "not_paid" &&
  !isOwn &&
  read.isOpen &&
  !read.shown.removed &&
  canBePaid(read) &&
  part.lastDay >= today() &&
  part.lastDay <= today() + PAY_AHEAD;

/**
 * Whether the side that reads can take back what it paid: the part did not come in
 * time. Of one that is live the hub says until when that side can object. The sentences
 * name the 7 days of `OBJECT_FOR` in the hub and the 62 of `PART_LIVE_BY`.
 */
const isReturnable = (shown: PartShown) =>
  shown.money === "paid" &&
  !shown.isOwn &&
  shown.objectUntil === null &&
  isLate(shown) &&
  !isHeldByDraft(shown);

/**
 * Whether the money of `shown` is there and what follows from that, a sentence
 * each. Where the hub hides the drafts, nothing here says whether it is public.
 */
function wordsOf(
  intl: IntlShape,
  read: PartsShown,
  { shown, other, isHidden }: { shown: PartShown; other: string; isHidden: boolean },
): string[] {
  const { own, isOwner, removed } = read.shown;
  const { part, money, isOwn, drafts } = shown;
  const organisation = isolate(own ?? "");
  const by = isOwn ? "you" : "other";
  if (money === "returned") {
    const who = isOwn ? other : organisation;
    return [intl.formatMessage({ id: "collaborations.money.returned" }, { who })];
  }
  if (money === "released")
    return [intl.formatMessage({ id: "collaborations.money.released" }, { by, who: other })];
  if (money === "disputed")
    return [intl.formatMessage({ id: "collaborations.money.disputed" }, { by, who: other })];
  if (money === "paid") {
    // The draft of a deleted account is gone, but the time to object is not.
    if (drafts[0]?.live_at != null || shown.objectUntil !== null) {
      const date = (shown.objectUntil ?? 0) * 1000;
      return [intl.formatMessage({ id: "collaborations.money.waits" }, { by, who: other, date })];
    }
    if (isLate(shown)) {
      const id = isHeldByDraft(shown)
        ? "collaborations.money.lateHeld"
        : isHidden
          ? "collaborations.money.lateHidden"
          : "collaborations.money.late";
      return [intl.formatMessage({ id }, { by, who: other })];
    }
    const begins = isHidden || drafts.length > 0 ? "nobody" : by;
    return [intl.formatMessage({ id: "collaborations.money.paid" }, { by: begins, who: other })];
  }
  // The page says that a moderator removed the request, and nobody can pay then.
  if (money !== "not_paid" || removed) return [];
  if (isLate(shown)) return [intl.formatMessage({ id: "collaborations.money.over" })];
  const words = [intl.formatMessage({ id: "collaborations.money.notPaid" }, { by, who: other })];
  if (isOwn) return words;
  // The page says why nobody pays for an organisation whose signature nobody can check.
  if (read.isUnproven) return words;
  if (!canBePaid(read)) return [intl.formatMessage({ id: "collaborations.money.nobodyThere" })];
  if (!read.isOpen) words.push(intl.formatMessage({ id: "collaborations.error.paidWorkClosed" }));
  else if (!isPayable(read, shown)) {
    const day = dateOf(intl, part.lastDay - PAY_AHEAD);
    words.push(intl.formatMessage({ id: "collaborations.money.payFrom" }, { organisation, day }));
  } else if (!isOwner)
    words.push(intl.formatMessage({ id: "collaborations.money.byOwner" }, { organisation }));
  return words;
}

/**
 * Whether the money of a part with a price is there. An owner of the side that
 * pays reads here what the payment means, and goes on to the provider's page.
 * An owner or admin takes the money back from here if the part did not come.
 */
export function MoneyOfPart({
  api,
  request,
  organisation,
  read,
  shown,
  other,
  isHidden,
  again,
  isBack,
}: {
  api: AccountApi;
  request: string;
  organisation: string | null;
  read: PartsShown;
  shown: PartShown;
  /** What names the other side. */
  other: string;
  /** Whether the hub hides the drafts of the part, and with them whether it is public. */
  isHidden: boolean;
  /** Reads the page again. */
  again: () => Promise<unknown>;
  /** Whether the browser came back from the page to pay for this part. */
  isBack: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<Problem | null>(null);
  const [hasLeft, setLeft] = useState(isBack);
  const [checking, setChecking] = useState(false);
  const [here] = useState(() => new AbortController());
  useEffect(() => () => here.abort(), [here]);
  const state = useRef<FocusTarget>(null);
  const {
    part: { price, lastDay, shows },
    money,
    at,
  } = shown;
  const mayPay = read.shown.isOwner && isPayable(read, shown);
  const mayTakeBack = isReturnable(shown);
  // Somebody else can sign or pay while a question is open. It closes then, so
  // nobody says yes to another price or to another question.
  const about = (may: boolean) => JSON.stringify([read.holds, money, price, may]);
  const paying = useConfirmation(about(mayPay));
  const returning = useConfirmation(about(mayTakeBack));
  const mayCheck = mayPay && hasLeft && !paying.confirming;
  // The button that asked again goes once the part is paid.
  useEffect(() => (mayCheck ? () => refocus(state.current) : undefined), [mayCheck]);
  // So does a question, with its button, once somebody else paid or the money moved.
  const isAsking = paying.confirming || returning.confirming;
  const [toPay, toTakeBack] = [paying.trigger, returning.trigger];
  useEffect(
    () =>
      isAsking ? () => refocus(toPay.current ?? toTakeBack.current ?? state.current) : undefined,
    [isAsking, toPay, toTakeBack],
  );
  const holds = useLatest(read.holds);
  if (price === null) return null;
  const amount = euros(intl, price);
  const own = isolate(read.shown.own ?? "");
  // One page can have several parts, also for the same price.
  const named = (label: string) => ({
    label,
    ...(read.parts.length > 1 && {
      name: intl.formatMessage({ id: "collaborations.money.ofPart" }, { number: at + 1, label }),
    }),
  });
  // The words of the part can be the other side's, so the question quotes them.
  const quoted = intl.formatMessage({ id: "collaborations.money.about" }, { part: isolate(shows) });
  const question = (...words: string[]) => [quoted, ...words].join("\n\n");
  const check = async () => {
    setChecking(true);
    await again();
    if (!here.signal.aborted) setChecking(false);
  };
  /** Runs `send`, which answers why it did not work, and reads the page again. */
  const run = async (send: () => Promise<Problem | null>) => {
    setAsking(true);
    setProblem(null);
    const failed = await send();
    // The hub refuses what changed since the page was read.
    if (!here.signal.aborted) await again();
    if (here.signal.aborted) return;
    setProblem(failed);
    setAsking(false);
    paying.close();
    returning.close();
    focus(state.current);
  };
  const pay = async (organisation: string, version: number): Promise<Problem | null> => {
    const page = await api.money.payPart(organisation, { request, version, index: at });
    if (!page.ok) return page.problem;
    if (here.signal.aborted) return null;
    // Both sides signed another version meanwhile, whose terms nobody read here.
    if (holds.current !== version) return { kind: "payment", code: "part_not_found" };
    const hasOpened = await leaveToPay(page.value, { organisation, request, at });
    if (hasOpened) setLeft(true);
    return hasOpened ? null : { kind: "unexpected" };
  };
  const takeBack = async (version: number) => {
    const sent = await api.collaborations.of(organisation).takeBackMoney(request, version, at);
    return sent.ok ? null : sent.problem;
  };
  return (
    <View ref={state} tabIndex={-1} testID="part-money" style={{ gap: theme.space.md }}>
      <View aria-live="polite" style={{ gap: theme.space.md }}>
        {wordsOf(intl, read, { shown, other, isHidden }).map((words) => (
          <Text key={words}>{words}</Text>
        ))}
      </View>
      {problem !== null && <ProblemNotice problem={problem} />}
      {mayCheck && (
        <>
          <Text aria-live="polite">
            {intl.formatMessage({
              id: checking ? "money.payment.reading" : "collaborations.money.justPaid",
            })}
          </Text>
          <PillButton
            {...named(intl.formatMessage({ id: "money.payment.check" }))}
            onPress={() => void check()}
          />
        </>
      )}
      {mayPay &&
        organisation !== null &&
        read.holds !== null &&
        (paying.confirming ? (
          <Confirm
            question={question(
              intl.formatMessage(
                { id: "collaborations.money.meansHeld" },
                { organisation: own, amount, who: other },
              ),
              intl.formatMessage(
                { id: "collaborations.money.meansBack" },
                { organisation: own, day: dateOf(intl, lastDay) },
              ),
              intl.formatMessage({ id: "collaborations.money.meansFixed" }),
              intl.formatMessage({ id: "money.give.provider" }),
            )}
            confirmLabel={intl.formatMessage({
              id: asking ? "money.opening" : "collaborations.money.goOn",
            })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => void run(() => pay(organisation, read.holds ?? 0))}
            onCancel={paying.cancel}
            busy={asking}
            inScroll
          />
        ) : (
          <PillButton
            ref={paying.trigger}
            variant="primary"
            {...named(intl.formatMessage({ id: "collaborations.money.pay" }, { amount }))}
            onPress={paying.ask}
          />
        ))}
      {mayTakeBack &&
        (returning.confirming ? (
          <Confirm
            question={question(
              intl.formatMessage(
                { id: "collaborations.money.takeBackMeans" },
                { organisation: own, amount, who: other },
              ),
            )}
            confirmLabel={intl.formatMessage({ id: "collaborations.money.takeBack" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => void run(() => takeBack(read.holds ?? 0))}
            onCancel={returning.cancel}
            busy={asking}
            inScroll
          />
        ) : (
          <PillButton
            ref={returning.trigger}
            {...named(intl.formatMessage({ id: "collaborations.money.takeBack" }))}
            onPress={returning.ask}
          />
        ))}
    </View>
  );
}
