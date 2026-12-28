import type { CollaborationTerms, TermsSide, TermsVersion } from "@whitespace/crypto";
import type { MessageId } from "@whitespace/i18n";
import { Checkbox, Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { type ReactNode, useEffect, useRef } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Choices } from "../components/Choices";
import { type FocusTarget, focus } from "../components/focus";
import { FormButtons, Warning } from "../members/form";
import { Section } from "../members/Section";
import type { Change } from "../members/useChange";
import { euros } from "../money/amount";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import type { TermsInput } from "./api";
import { dateOf, paid, priceWords, type Who } from "./TermsText";
import {
  centsIn,
  dayIn,
  inputOf,
  isLate,
  isTooLong,
  LIMITS,
  newPart,
  numberIn,
  type PartDraft,
  priceOf,
  pricesBeyond,
  startsLate,
  type TermsDraft,
} from "./termsDraft";

const SIDES: readonly TermsSide[] = ["first", "second"];
const KINDS = ["post", "story"] as const;

/**
 * The form for version `number` of the terms. It says what is wrong with a
 * field under it, and offers to send once nothing is missing.
 */
export function TermsForm({
  draft,
  enter,
  number,
  held,
  newer,
  side,
  payers,
  commission,
  who,
  named,
  change,
  send,
  cancel,
}: {
  draft: TermsDraft;
  enter: (draft: TermsDraft) => void;
  number: number;
  /** The terms that hold, `null` while none do. */
  held: CollaborationTerms | null;
  /** The version that came after the one the draft began with, `null` without one. */
  newer: TermsVersion | null;
  side: TermsSide;
  /** The sides that can pay. */
  payers: readonly TermsSide[];
  /** What the hub would write beside prices, `null` while it takes none. */
  commission: number | null;
  /** Whom a side is, for a button that stands alone. */
  who: Who;
  /** The same within a sentence. */
  named: Who;
  change: Change;
  send: (input: TermsInput) => void;
  cancel: () => void;
}) {
  const intl = useIntl();
  const say = (id: MessageId, values?: Record<string, string | number>) =>
    intl.formatMessage({ id }, values);
  const partsStart = useRef<FocusTarget>(null);
  // Parts that were there when the form opened take no focus.
  const added = useRef<number>(null);
  const { parts, payer, isMonthly } = draft;
  // Prices that were there before the hub closed show, or they would go out unseen,
  // and their fields stay while the person takes the last one out.
  const hadPrices = useRef(false);
  hadPrices.current ||= parts.some(({ price }) => price);
  const hasPrices = !isMonthly && payer !== null && (commission !== null || hadPrices.current);
  // One organisation pays and a person delivers. What holds stays what it is.
  const mayBeMonthly = held === null && payers.length === 1 && commission !== null;
  const disabled = change.busy;
  const set = (changed: Partial<TermsDraft>) => enter({ ...draft, ...changed });
  const setPart = (part: PartDraft) =>
    set({ parts: parts.map((other) => (other.key === part.key ? part : other)) });
  const tooLong = (text: string, most: number) =>
    isTooLong(text, most) ? { error: say("collaborations.write.tooLong", { most }) } : {};
  const numberField = (field: "answerDays" | "changeRounds" | "publicDays") => {
    const [least, most] = LIMITS[field];
    const limits = say("collaborations.write.limits", { least, most });
    return (
      <TextField
        testID={`terms-${field}`}
        label={say(`collaborations.write.${field}`)}
        value={draft[field]}
        onChangeText={(text) => set({ [field]: text })}
        inputMode="numeric"
        autoComplete="off"
        {...(numberIn(draft[field], LIMITS[field]) === null ? { error: limits } : { hint: limits })}
        disabled={disabled}
      />
    );
  };
  const sides = (selected: TermsSide, choose: (side: TermsSide) => void, among = SIDES) =>
    among.map((of) => (
      <Choice
        key={of}
        label={who(of) ?? say("collaborations.write.you")}
        selected={selected === of}
        choose={() => choose(of)}
        disabled={disabled}
      />
    ));
  const input = inputOf(draft, number, held);
  // After a lost answer "Try again" sends the same, and a second button could send it as one more version.
  const lost = change.failed !== null && change.failed.again !== null;
  const dropped = newer?.terms && input ? pricesBeyond(newer.terms, input) : [];
  const question =
    dropped.length === 0
      ? null
      : say("collaborations.write.drops", {
          number: newer?.number ?? 0,
          dropped: dropped.length,
          prices: intl.formatList(dropped.map((price) => euros(intl, price))),
        });
  const { confirming, ask, cancel: keep, trigger } = useConfirmation(question);
  return (
    <>
      <Panel gap="lg">
        <Warning id="collaborations.write.intro" testID="terms-form" />
        <TextField
          testID="terms-title"
          label={say("collaborations.write.title")}
          {...(!isMonthly && { hint: say("collaborations.write.titleHint") })}
          value={draft.title}
          onChangeText={(title) => set({ title })}
          autoComplete="off"
          {...tooLong(draft.title, LIMITS.title)}
          disabled={disabled}
        />
        {mayBeMonthly && (
          <Choices
            question={say("collaborations.write.agreeOn")}
            description={isMonthly ? [say("collaborations.write.monthlyMeans")] : []}
            testID="terms-kind"
          >
            {[false, true].map((monthly) => (
              <Choice
                key={String(monthly)}
                label={say(`collaborations.write.${monthly ? "monthly" : "once"}`)}
                selected={isMonthly === monthly}
                choose={() => set({ isMonthly: monthly })}
                disabled={disabled}
              />
            ))}
          </Choices>
        )}
        {isMonthly && payer !== null && (
          <MonthlyFields
            {...{ draft, held, commission, set, disabled }}
            name={named(payer === "first" ? "second" : "first")}
          />
        )}
        {isMonthly ? null : held === null ? (
          <Choices question={say("collaborations.write.owner")} testID="terms-owner">
            {sides(draft.owner, (owner) => set({ owner }))}
          </Choices>
        ) : (
          <Text>{say("collaborations.write.ownerStays")}</Text>
        )}
        {hasPrices && payers.length > 1 && (
          <Choices question={say("collaborations.write.payer")} testID="terms-payer">
            {sides(payer, (chosen) => set({ payer: chosen }), payers)}
          </Choices>
        )}
        {hasPrices && commission !== null && (
          <Text testID="terms-commission">
            {paid({ payer, commissionRate: commission }, intl, named)}
          </Text>
        )}
        {!isMonthly && numberField("answerDays")}
        {!isMonthly && numberField("changeRounds")}
        {parts.some(({ kind }) => kind === "post") && numberField("publicDays")}
        {!isMonthly && (
          <Checkbox
            label={say("collaborations.terms.figuresYes")}
            checked={draft.figures}
            onChange={(figures) => set({ figures })}
            disabled={disabled}
          />
        )}
        <TextField
          testID="terms-agreed"
          label={say("collaborations.terms.field.agreed")}
          value={draft.agreed}
          onChangeText={(agreed) => set({ agreed })}
          multiline
          {...tooLong(draft.agreed, LIMITS.agreed)}
          disabled={disabled}
        />
      </Panel>
      <Section
        title={say(isMonthly ? "collaborations.terms.monthParts" : "collaborations.terms.parts")}
        start={partsStart}
      >
        {parts.map((part, at) => (
          <PartFields key={part.key} at={at} isNew={added.current === part.key}>
            <Choices question={say("collaborations.write.kind")} testID="part-kind">
              {KINDS.map((kind) => (
                <Choice
                  key={kind}
                  label={say(`collaborations.write.${kind}`)}
                  selected={part.kind === kind}
                  choose={() => setPart({ ...part, kind })}
                  disabled={disabled}
                />
              ))}
            </Choices>
            {!isMonthly && (
              <Choices question={say("collaborations.write.by")} testID="part-by">
                {sides(part.by, (by) => setPart({ ...part, by }))}
              </Choices>
            )}
            <TextField
              testID="part-shows"
              label={say("collaborations.write.shows")}
              value={part.shows}
              onChangeText={(shows) => setPart({ ...part, shows })}
              multiline
              {...tooLong(part.shows, LIMITS.part)}
              disabled={disabled}
            />
            {!isMonthly && <DaysField {...{ part, payer, held, setPart, disabled }} />}
            {hasPrices && (
              <PriceField
                {...{ part, payer, commission, setPart, disabled }}
                name={named(part.by)}
              />
            )}
            {parts.length > 1 && (
              <PillButton
                label={say("collaborations.write.removePart", { number: at + 1 })}
                onPress={() => {
                  set({ parts: parts.filter((other) => other !== part) });
                  focus(partsStart.current);
                }}
                disabled={disabled}
              />
            )}
          </PartFields>
        ))}
        {parts.length < LIMITS.parts && (
          <PillButton
            label={say("collaborations.write.addPart")}
            onPress={() => {
              const key = Math.max(...parts.map((part) => part.key)) + 1;
              added.current = key;
              set({ parts: [...parts, newPart(key, side)] });
            }}
            disabled={disabled}
          />
        )}
      </Section>
      <Panel gap="lg">
        <TextField
          testID="terms-note"
          label={say("collaborations.terms.note")}
          hint={say("collaborations.write.noteHint")}
          value={draft.note}
          onChangeText={(note) => set({ note })}
          multiline
          {...tooLong(draft.note, LIMITS.note)}
          disabled={disabled}
        />
        {input === null && (
          <Text tone="muted">
            {say(
              isMonthly ? "collaborations.write.monthlyMissing" : "collaborations.write.missing",
            )}
          </Text>
        )}
        {confirming && question !== null && input !== null && !lost ? (
          <Confirm
            question={question}
            confirmLabel={say("collaborations.write.send", { number })}
            cancelLabel={say("common.cancel")}
            onConfirm={() => send(input)}
            onCancel={keep}
            busy={change.busy}
            inScroll
          />
        ) : (
          <FormButtons
            trigger={trigger}
            label={say("collaborations.write.send", { number })}
            send={() => (question === null ? input !== null && send(input) : ask())}
            change={change}
            cancel={cancel}
            ready={input !== null && !lost && newer?.terms !== null}
          />
        )}
      </Panel>
    </>
  );
}

function Choice({
  label,
  selected,
  choose,
  disabled,
}: {
  label: string;
  selected: boolean;
  choose: () => void;
  disabled: boolean;
}) {
  return (
    <PillButton
      label={label}
      variant={selected ? "primary" : "outline"}
      active={selected}
      onPress={choose}
      disabled={disabled}
    />
  );
}

/** What each month of a partnership costs, with what is left of it, and when the last one begins. */
function MonthlyFields({
  draft,
  held,
  commission,
  name,
  set,
  disabled,
}: {
  draft: TermsDraft;
  held: CollaborationTerms | null;
  commission: number | null;
  /** Who delivers, `null` for the reader. */
  name: string | null;
  set: (changed: Partial<TermsDraft>) => void;
  disabled: boolean;
}) {
  const intl = useIntl();
  const { fee, lastDays, lastStart } = draft;
  const cents = centsIn(fee);
  const [least, most] = LIMITS.price;
  const limits = { minimum: euros(intl, least), maximum: euros(intl, most) };
  const [first, last] = LIMITS.days;
  const error =
    lastStart === undefined
      ? intl.formatMessage({ id: "collaborations.write.limits" }, { least: first, most: last })
      : startsLate(draft, held) && intl.formatMessage({ id: "collaborations.write.late" });
  return (
    <>
      <TextField
        testID="terms-fee"
        label={intl.formatMessage({ id: "collaborations.write.fee" })}
        value={fee}
        onChangeText={(text) => set({ fee: text })}
        inputMode="decimal"
        autoComplete="off"
        hint={
          cents === undefined || commission === null
            ? intl.formatMessage({ id: "collaborations.write.feeHint" }, limits)
            : priceWords(intl, cents, commission, name)
        }
        {...(cents === undefined &&
          fee.trim() !== "" && {
            error: intl.formatMessage({ id: "money.give.outside" }, limits),
          })}
        disabled={disabled}
      />
      <TextField
        testID="terms-lastDays"
        label={intl.formatMessage({ id: "collaborations.write.lastMonth" })}
        value={lastDays}
        onChangeText={(text) =>
          set({
            lastDays: text,
            lastStart: text.trim() === "" ? null : (dayIn(text) ?? undefined),
          })
        }
        inputMode="numeric"
        autoComplete="off"
        hint={
          lastStart == null
            ? intl.formatMessage({ id: "collaborations.write.lastMonthHint" })
            : intl.formatMessage(
                { id: "collaborations.terms.lastMonth" },
                { day: dateOf(intl, lastStart) },
              )
        }
        {...(error !== false && { error })}
        disabled={disabled}
      />
    </>
  );
}

/** In how many days a part goes live, with the day that this means below it. */
function DaysField({
  part,
  payer,
  held,
  setPart,
  disabled,
}: {
  part: PartDraft;
  payer: TermsSide | null;
  held: CollaborationTerms | null;
  setPart: (part: PartDraft) => void;
  disabled: boolean;
}) {
  const intl = useIntl();
  const { days, lastDay } = part;
  const [least, most] = LIMITS.days;
  const isOutside = days.trim() !== "" && lastDay === null;
  const error = isOutside
    ? intl.formatMessage({ id: "collaborations.write.limits" }, { least, most })
    : isLate(part, payer, held) && intl.formatMessage({ id: "collaborations.write.late" });
  return (
    <TextField
      testID="part-days"
      label={intl.formatMessage({ id: "collaborations.write.days" })}
      value={days}
      onChangeText={(text) => setPart({ ...part, days: text, lastDay: dayIn(text) })}
      inputMode="numeric"
      autoComplete="off"
      hint={
        lastDay === null
          ? intl.formatMessage({ id: "collaborations.write.daysHint" })
          : intl.formatMessage(
              { id: "collaborations.terms.partUntil" },
              { day: dateOf(intl, lastDay) },
            )
      }
      {...(error !== false && { error })}
      disabled={disabled}
    />
  );
}

/** What the other side pays for a part, with what is left of it for whoever delivers. */
function PriceField({
  part,
  payer,
  commission,
  name,
  setPart,
  disabled,
}: {
  part: PartDraft;
  payer: TermsSide;
  commission: number | null;
  /** Who delivers it, `null` for the reader. */
  name: string | null;
  setPart: (part: PartDraft) => void;
  disabled: boolean;
}) {
  const intl = useIntl();
  if (part.by === payer)
    return <Text tone="muted">{intl.formatMessage({ id: "collaborations.write.noPrice" })}</Text>;
  const price = priceOf(part, payer);
  const [least, most] = LIMITS.price;
  const limits = { minimum: euros(intl, least), maximum: euros(intl, most) };
  return (
    <TextField
      testID="part-price"
      label={intl.formatMessage({ id: "collaborations.write.price" })}
      value={part.price}
      onChangeText={(text) => setPart({ ...part, price: text })}
      inputMode="decimal"
      autoComplete="off"
      hint={
        price == null || commission === null
          ? intl.formatMessage({ id: "collaborations.write.priceHint" }, limits)
          : priceWords(intl, price, commission, name)
      }
      {...(price === undefined && {
        error: intl.formatMessage({ id: "money.give.outside" }, limits),
      })}
      disabled={disabled}
    />
  );
}

/** The fields of one part. A new one takes focus, since the button that made it moved away. */
function PartFields({ at, isNew, children }: { at: number; isNew: boolean; children: ReactNode }) {
  const intl = useIntl();
  const start = useRef<FocusTarget>(null);
  const opened = useRef(isNew);
  useEffect(() => {
    if (opened.current) focus(start.current);
  }, []);
  return (
    <Panel gap="lg" testID="part-fields">
      <View ref={start} tabIndex={-1}>
        <Text variant="label" level={3}>
          {intl.formatMessage({ id: "collaborations.write.part" }, { number: at + 1 })}
        </Text>
      </View>
      {children}
    </Panel>
  );
}
