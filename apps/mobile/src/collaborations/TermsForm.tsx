import type { CollaborationTerms, TermsSide } from "@whitespace/crypto";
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
import type { TermsInput } from "./api";
import { dateOf, type Who } from "./TermsText";
import {
  dayIn,
  inputOf,
  isLate,
  isTooLong,
  LIMITS,
  newPart,
  numberIn,
  type PartDraft,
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
  side,
  who,
  change,
  send,
  cancel,
}: {
  draft: TermsDraft;
  enter: (draft: TermsDraft) => void;
  number: number;
  /** The terms that hold, `null` while none do. */
  held: CollaborationTerms | null;
  side: TermsSide;
  /** Whom a side is, for a button that stands alone. */
  who: Who;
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
  const { parts } = draft;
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
  const sides = (selected: TermsSide, choose: (side: TermsSide) => void) =>
    SIDES.map((of) => (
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
  return (
    <>
      <Panel gap="lg">
        <Warning id="collaborations.write.intro" testID="terms-form" />
        <TextField
          testID="terms-title"
          label={say("collaborations.write.title")}
          hint={say("collaborations.write.titleHint")}
          value={draft.title}
          onChangeText={(title) => set({ title })}
          autoComplete="off"
          {...tooLong(draft.title, LIMITS.title)}
          disabled={disabled}
        />
        {held === null ? (
          <Choices question={say("collaborations.write.owner")} testID="terms-owner">
            {sides(draft.owner, (owner) => set({ owner }))}
          </Choices>
        ) : (
          <Text>{say("collaborations.write.ownerStays")}</Text>
        )}
        {numberField("answerDays")}
        {numberField("changeRounds")}
        {parts.some(({ kind }) => kind === "post") && numberField("publicDays")}
        <Checkbox
          label={say("collaborations.terms.figuresYes")}
          checked={draft.figures}
          onChange={(figures) => set({ figures })}
          disabled={disabled}
        />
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
      <Section title={say("collaborations.terms.parts")} start={partsStart}>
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
            <Choices question={say("collaborations.write.by")} testID="part-by">
              {sides(part.by, (by) => setPart({ ...part, by }))}
            </Choices>
            <TextField
              testID="part-shows"
              label={say("collaborations.write.shows")}
              value={part.shows}
              onChangeText={(shows) => setPart({ ...part, shows })}
              multiline
              {...tooLong(part.shows, LIMITS.part)}
              disabled={disabled}
            />
            <DaysField {...{ part, held, setPart, disabled }} />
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
        {input === null && <Text tone="muted">{say("collaborations.write.missing")}</Text>}
        <FormButtons
          label={say("collaborations.write.send", { number })}
          send={() => input !== null && send(input)}
          change={change}
          cancel={cancel}
          ready={input !== null && !lost}
        />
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

/** In how many days a part goes live, with the day that this means below it. */
function DaysField({
  part,
  held,
  setPart,
  disabled,
}: {
  part: PartDraft;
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
    : isLate(part, held) && intl.formatMessage({ id: "collaborations.write.late" });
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
