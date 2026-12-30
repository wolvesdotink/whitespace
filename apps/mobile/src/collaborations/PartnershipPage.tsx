import { Checkbox, Panel, PillButton, Text, useTheme } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { View } from "react-native";
import { ActionScreen } from "../components/ActionScreen";
import { type FocusTarget, focus } from "../components/focus";
import { isolate } from "../i18n/isolate";
import { Section } from "../members/Section";
import { ChangeNotice, useChange } from "../members/useChange";
import { euros } from "../money/amount";
import { leaveToPay } from "../money/leaveFor";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { useLatest } from "../page/LikeControl";
import { commentsHref } from "../people/routes";
import type { AccountApi, Outcome } from "../session/controller";
import { dateOf } from "../statements/sentences";
import { SignersCameBack, SignersGone, WithOther } from "./ActsFor";
import type { PartnershipMonth } from "./api";
import { ObjectionOfPart } from "./ObjectionOfPart";
import { PayerSetUp } from "./PayerSetUp";
import {
  canBePaid,
  isMonthOver,
  isOtherDeleted,
  type MonthShown,
  type PartnershipShown,
  type PartsShown,
} from "./parts";
import { objectionHref } from "./routes";
import { whoOf } from "./TermsScreen";
import { monthLines, PartWords } from "./TermsText";
import { today } from "./termsDraft";

/** What names a month: its days, where the reader is. */
export const monthName = (intl: IntlShape, { begins_at, ends_at }: PartnershipMonth) =>
  ends_at == null
    ? intl.formatMessage({ id: "collaborations.partnership.since" }, { from: dateOf(begins_at) })
    : intl.formatMessage(
        { id: "collaborations.partnership.month" },
        { from: dateOf(begins_at), to: dateOf(ends_at) },
      );

/** Whether `newest` is a paid month that runs now, also while the bank of the payer asks for its money. */
const isRunning = (newest: PartnershipMonth | undefined) =>
  newest !== undefined && newest.money !== "returned" && !isMonthOver(newest);

/** Where the partnership stands and what follows from that, a sentence each. */
function wordsOf(
  intl: IntlShape,
  read: PartsShown,
  { stand, terms, isPayer }: PartnershipShown,
  other: string,
): string[] {
  const {
    state,
    ended_by,
    payable,
    months: [newest],
  } = stand;
  const organisation = isolate(read.shown.own ?? "");
  const runs = isRunning(newest);
  const words: string[] = [];
  if (ended_by != null) {
    const by = ended_by !== read.shown.side ? "other" : isPayer ? "side" : "you";
    words.push(intl.formatMessage({ id: "collaborations.partnership.ended" }, { by, who: other }));
  }
  switch (state) {
    case "not_paid":
      words.push(intl.formatMessage({ id: "collaborations.partnership.notPaid" }));
      break;
    case "running":
      words.push(
        intl.formatMessage({
          id: runs ? "collaborations.partnership.running" : "collaborations.partnership.between",
        }),
      );
      break;
    case "waiting":
      words.push(intl.formatMessage({ id: "collaborations.partnership.waiting" }));
      if (!runs) words.push(intl.formatMessage({ id: "collaborations.partnership.countsNot" }));
      if (isPayer) words.push(intl.formatMessage({ id: "collaborations.partnership.sameCard" }));
      break;
    case "ending":
      words.push(intl.formatMessage({ id: "collaborations.partnership.ending" }));
      break;
    case "over":
      words.push(
        intl.formatMessage(
          { id: "collaborations.partnership.over" },
          { payable: payable ? "yes" : "no" },
        ),
      );
  }
  if (payable && canBePaid(read) && !(isPayer && read.shown.isOwner))
    words.push(
      isPayer
        ? intl.formatMessage({ id: "collaborations.partnership.byOwner" }, { organisation })
        : intl.formatMessage({ id: "collaborations.partnership.canPay" }, { who: other }),
    );
  if (state === "not_paid" && !read.isUnproven && !canBePaid(read))
    words.push(intl.formatMessage({ id: "collaborations.partnership.nobodyThere" }));
  else if (state === "not_paid" && !read.isOpen)
    words.push(intl.formatMessage({ id: "collaborations.error.paidWorkClosed" }));
  // The hub calls it over once no first month can begin any more.
  const { lastStart } = terms.monthly;
  if (
    state === "over" &&
    newest === undefined &&
    ended_by == null &&
    !read.shown.removed &&
    lastStart !== null &&
    lastStart < today()
  )
    words.push(intl.formatMessage({ id: "collaborations.partnership.tooLate" }));
  if (runs && !isPayer) words.push(intl.formatMessage({ id: "collaborations.partnership.choose" }));
  return words;
}

/**
 * A partnership whose terms hold: where it stands, what a month costs and
 * owes, and the paid months with what was published for each. An owner of the
 * side that pays goes on to the provider's page from here, either side ends it,
 * and each says whether its own page shows it.
 */
export function PartnershipPage({
  api,
  request,
  organisation,
  read,
  partnership,
  again,
  leave,
  isBack,
}: {
  api: AccountApi;
  request: string;
  organisation: string | null;
  read: PartsShown;
  partnership: PartnershipShown;
  /** Reads the page again. */
  again: () => Promise<unknown>;
  leave: () => void;
  /** Whether the browser came back from the page to pay for it. */
  isBack: boolean;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const linkTo = useLinkTo();
  const { shown } = read;
  const { stand, terms, isPayer, months } = partnership;
  const { holds, state, payable } = stand;
  const change = useChange(() => void again());
  const [hasLeft, setLeft] = useState(isBack);
  const [here] = useState(() => new AbortController());
  useEffect(() => () => here.abort(), [here]);
  const top = useRef<FocusTarget>(null);
  const isPayable = isPayer && payable && !shown.removed && canBePaid(read);
  const mayPay = isPayable && shown.isOwner;
  const mayEnd =
    stand.ended_by == null &&
    (payable || state === "not_paid" || state === "running" || state === "waiting");
  // Somebody else can sign, pay or end it while a question is open. It closes then.
  const about = (may: boolean) => JSON.stringify([holds, state, months[0]?.key, may]);
  const paying = useConfirmation(about(mayPay));
  const ending = useConfirmation(about(mayEnd));
  const latest = useLatest(holds);
  const who = whoOf(shown, intl, "collaborations.terms.nobody");
  const other = who(shown.side === "first" ? "second" : "first") ?? "";
  const own = isolate(shown.own ?? "");
  const amount = euros(intl, terms.monthly.fee);
  const side = api.collaborations.of(organisation);
  /** Sends a change and reads the page again before the question about it closes. */
  const run = async (send: () => Promise<Outcome<null>>) => {
    const isDone = await change.run(
      async () => {
        const sent = await send();
        if (sent.ok && !here.signal.aborted) await again();
        return sent;
      },
      () => {},
    );
    if (here.signal.aborted) return;
    paying.close();
    ending.close();
    if (isDone) focus(top.current);
  };
  const pay = async (organisation: string): Promise<Outcome<null>> => {
    const page = await api.money.payPart(organisation, { request, version: holds });
    if (!page.ok) return page;
    if (here.signal.aborted) return { ok: true, value: null };
    // Both sides signed another version meanwhile, whose fee nobody read here.
    if (latest.current !== holds)
      return { ok: false, problem: { kind: "payment", code: "part_not_found" } };
    const hasOpened = await leaveToPay(page.value, { organisation, request, at: "month" });
    if (hasOpened) setLeft(true);
    return hasOpened ? { ok: true, value: null } : { ok: false, problem: { kind: "unexpected" } };
  };
  const cancelLabel = intl.formatMessage({ id: "common.cancel" });
  return (
    <ActionScreen
      testID="partnership"
      back={leave}
      {...(change.failed !== null && { actions: <ChangeNotice change={change} /> })}
    >
      <Text variant="headline" level={1}>
        {intl.formatMessage({ id: "collaborations.partnership.title" })}
      </Text>
      <WithOther shown={shown} />
      <SignersGone {...{ read, request, organisation }} />
      <SignersCameBack read={read} />
      <View
        ref={top}
        tabIndex={-1}
        testID="partnership-state"
        aria-live="polite"
        style={{ gap: theme.space.md }}
      >
        {wordsOf(intl, read, partnership, other).map((words) => (
          <Text key={words}>{words}</Text>
        ))}
      </View>
      {isPayable && organisation !== null && (
        <PayerSetUp {...{ api, organisation }} own={shown.own} isOwner={shown.isOwner} />
      )}
      {mayPay && hasLeft && !paying.confirming && (
        <>
          <Text>{intl.formatMessage({ id: "collaborations.money.justPaid" })}</Text>
          <PillButton
            label={intl.formatMessage({ id: "money.payment.check" })}
            onPress={() => void again()}
          />
        </>
      )}
      {mayPay &&
        organisation !== null &&
        (paying.confirming ? (
          <Confirm
            question={[
              intl.formatMessage(
                { id: "collaborations.partnership.means" },
                { organisation: own, amount },
              ),
              intl.formatMessage(
                { id: "collaborations.partnership.meansHeld" },
                { organisation: own, who: other },
              ),
              intl.formatMessage({ id: "collaborations.partnership.meansEnd" }),
              intl.formatMessage({ id: "money.give.provider" }),
            ].join("\n\n")}
            confirmLabel={intl.formatMessage({
              id: change.busy ? "money.opening" : "collaborations.money.goOn",
            })}
            cancelLabel={cancelLabel}
            onConfirm={() => void run(() => pay(organisation))}
            onCancel={paying.cancel}
            busy={change.busy}
            inScroll
          />
        ) : (
          <PillButton
            ref={paying.trigger}
            variant="primary"
            label={intl.formatMessage({ id: "collaborations.partnership.pay" }, { amount })}
            onPress={paying.ask}
            disabled={change.busy}
          />
        ))}
      {/* Before the terms: a month that is over waits a few days for a word. */}
      {months.length > 0 && (
        <Section title={intl.formatMessage({ id: "collaborations.partnership.months" })}>
          {months.map((month) => (
            <Month
              key={month.key}
              shown={month}
              other={other}
              gone={isOtherDeleted(read)}
              own={shown.own}
              isUnproven={read.isUnproven}
              busy={change.busy}
              confirm={() => run(() => side.confirmMonth(request, month.month.id))}
              object={linkTo(objectionHref(request, month.month.id, organisation))}
              read={(post) => linkTo(commentsHref(post))}
            />
          ))}
        </Section>
      )}
      <Panel testID="partnership-terms">
        {monthLines(terms.monthly, terms.payment, intl, who).map(({ field, text }) => (
          <View key={field}>
            <Text variant="caption" tone="muted">
              {intl.formatMessage({ id: field })}
            </Text>
            <Text>{text}</Text>
          </View>
        ))}
      </Panel>
      <Section title={intl.formatMessage({ id: "collaborations.terms.monthParts" })}>
        {terms.parts.map((part, at) => (
          // Parts have no id, and two can say the same.
          // biome-ignore lint/suspicious/noArrayIndexKey: a version never changes.
          <Panel key={at}>
            <PartWords {...{ part, payment: terms.payment, who }} />
          </Panel>
        ))}
      </Section>
      {(state !== "over" || payable) && (
        <Checkbox
          label={
            isPayer
              ? intl.formatMessage(
                  { id: "collaborations.partnership.showOrganisation" },
                  { organisation: own },
                )
              : intl.formatMessage({ id: "collaborations.partnership.show" })
          }
          checked={stand.shown}
          onChange={(next) => void run(() => side.showPartnership(request, next))}
          disabled={change.busy || (read.isUnproven && !stand.shown)}
          hint={intl.formatMessage({ id: "collaborations.partnership.showMeans" }, { who: other })}
        />
      )}
      {mayEnd &&
        (ending.confirming ? (
          <Confirm
            question={intl.formatMessage(
              { id: "collaborations.partnership.endMeans" },
              { who: other, paid: isRunning(stand.months[0]) ? "yes" : "no" },
            )}
            confirmLabel={intl.formatMessage({ id: "collaborations.partnership.end" })}
            cancelLabel={cancelLabel}
            onConfirm={() => void run(() => side.endPartnership(request))}
            onCancel={ending.cancel}
            busy={change.busy}
            inScroll
          />
        ) : (
          <PillButton
            ref={ending.trigger}
            label={intl.formatMessage({ id: "collaborations.partnership.end" })}
            onPress={ending.ask}
            disabled={change.busy}
          />
        ))}
    </ActionScreen>
  );
}

/** Where the money of a month is, and what follows from that. */
function moneyWords(
  intl: IntlShape,
  { month, isOwn }: MonthShown,
  { other, own }: { other: string; own: string | null },
): string | null {
  const by = isOwn ? "you" : "other";
  switch (month.money) {
    case "not_paid":
    // `ObjectionOfPart` says it.
    case "objected":
      return null;
    case "paid": {
      const until = month.confirm_by ?? null;
      return until === null
        ? intl.formatMessage({ id: "collaborations.partnership.monthPaid" })
        : intl.formatMessage(
            { id: "collaborations.partnership.monthWaits" },
            { by, who: other, date: dateOf(until) },
          );
    }
    case "disputed":
      return intl.formatMessage({ id: "collaborations.partnership.monthDisputed" }, { by });
    case "released":
      return intl.formatMessage(
        { id: "collaborations.partnership.monthReleased" },
        { by, who: other },
      );
    case "returned":
      return intl.formatMessage(
        { id: "collaborations.partnership.monthReturned" },
        { who: isOwn ? other : isolate(own ?? "") },
      );
  }
}

/** A paid month, with what its author published for it. */
function Month({
  shown,
  other,
  gone,
  own,
  isUnproven,
  busy,
  confirm,
  object,
  read,
}: {
  shown: MonthShown;
  /** What names the other side. */
  other: string;
  /** Whether its account is deleted. */
  gone: boolean;
  own: string | null;
  /** Whether nobody can check that the own side signed. A yes would let the money go. */
  isUnproven: boolean;
  busy: boolean;
  confirm: () => Promise<void>;
  /** Opens the form for an objection to it. */
  object: ReturnType<ReturnType<typeof useLinkTo>>;
  /** Opens a post. */
  read: (post: string) => ReturnType<ReturnType<typeof useLinkTo>>;
}) {
  const intl = useIntl();
  const { month, isOwn } = shown;
  const name = monthName(intl, month);
  const mayConfirm = !isOwn && !isUnproven && month.money === "paid" && month.confirm_by != null;
  const confirming = useConfirmation(mayConfirm);
  const money = moneyWords(intl, shown, { other, own });
  // A month whose money went back gets nothing more, also before its last day.
  const over = isMonthOver(month) || month.money === "returned";
  return (
    <Panel testID="partnership-month">
      <Text variant="label" level={3}>
        {name}
      </Text>
      {money !== null && <Text>{money}</Text>}
      <Text>
        {intl.formatMessage(
          { id: "collaborations.partnership.published" },
          { count: month.posts.length, over: over ? "yes" : "no" },
        )}
      </Text>
      {month.posts.map(({ post_id, story_id, published_at }) =>
        post_id == null ? (
          <Text key={story_id}>
            {intl.formatMessage(
              { id: "collaborations.partnership.story" },
              { date: dateOf(published_at) },
            )}
          </Text>
        ) : (
          <PillButton
            key={post_id}
            label={intl.formatMessage(
              { id: "collaborations.partnership.post" },
              { date: dateOf(published_at) },
            )}
            {...read(post_id)}
          />
        ),
      )}
      {mayConfirm &&
        (confirming.confirming ? (
          <Confirm
            question={intl.formatMessage(
              { id: "collaborations.partnership.confirmMeans" },
              { month: name, who: other },
            )}
            confirmLabel={intl.formatMessage({ id: "collaborations.partnership.confirm" })}
            cancelLabel={intl.formatMessage({ id: "common.cancel" })}
            onConfirm={() => void confirm().then(confirming.close)}
            onCancel={confirming.cancel}
            busy={busy}
            inScroll
          />
        ) : (
          <PillButton
            ref={confirming.trigger}
            label={intl.formatMessage({ id: "collaborations.partnership.confirm" })}
            onPress={confirming.ask}
            disabled={busy}
          />
        ))}
      <ObjectionOfPart {...{ shown, own, other, gone }} number={null} write={object} />
    </Panel>
  );
}
