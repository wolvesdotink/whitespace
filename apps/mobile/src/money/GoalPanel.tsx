import { Checkbox, Panel, PillButton, Text, TextField } from "@whitespace/ui";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { Choices } from "../components/Choices";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { newCreationKey } from "../members/CreateScreen";
import { useLinkTo } from "../navigation/useLinkTo";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { checkBio } from "../profile/rules";
import type { Problem } from "../session/problems";
import { centsOf, euros } from "./amount";
import type { Raising, RaisingApi } from "./api";
import { RaisedView } from "./Raised";
import { useRead } from "./useRead";

/** The smallest goal the hub takes, in euro cents. */
const SMALLEST = 10_000;

type Wish = Parameters<RaisingApi["raise"]>[0];

type Props = {
  api: RaisingApi;
  /** Whose money it is. */
  of: "person" | "organisation" | "project";
  /** Whether they can receive money now. */
  able: boolean;
  /** Whether nobody can support them on this hub. Then they can only take back what they set before. */
  onlyPays?: boolean;
  /** Whether the reader sets the goal. The other members of a project read it. */
  isOwner?: boolean;
};

/**
 * What a person, an organisation or a project collects money for, and what
 * others see of it and of the total. Who cannot receive money now can still
 * change or end a goal and take back a yes to the total, and so can people on a
 * hub that is not open for goals.
 */
export function GoalPanel(props: Props) {
  const { api, of, able, onlyPays = false, isOwner = true } = props;
  const intl = useIntl();
  const [answer, again] = useRead(api.readRaising);
  if (answer === null) return null;
  if (!answer.ok) {
    const action = {
      label: intl.formatMessage({ id: "common.tryAgain" }),
      onPress: () => void again(),
    };
    return (
      <Panel>
        <ProblemNotice problem={answer.problem} action={action} />
      </Panel>
    );
  }
  const { goal, total } = answer.value;
  // A project that nobody can give to yet has nothing to say here.
  if (of === "project" && !goal && total === 0 && !(isOwner && able)) return null;
  return <Raise {...{ api, of, able, onlyPays, isOwner, again }} raising={answer.value} />;
}

function Raise({
  api,
  of: whose,
  able,
  onlyPays,
  isOwner,
  raising,
  again,
}: Required<Props> & {
  raising: Raising;
  again: () => Promise<unknown>;
}) {
  const intl = useIntl();
  const linkTo = useLinkTo();
  const goal = raising.goal ?? null;
  const [editing, setEditing] = useState(false);
  const [asking, setAsking] = useState(false);
  const [problem, setProblem] = useState<{ of: "goal" | "total"; problem: Problem } | null>(null);
  const { confirming, ask, cancel, close, trigger } = useConfirmation(goal?.id);
  const heading = useRef<FocusTarget>(null);
  /** The words of the goal that this form showed or sent. Others come from another device. */
  const known = useRef<unknown[]>([]);
  // The button that was pressed is gone, and what it led to stands under the heading.
  const stage = `${editing} ${goal?.id}`;
  const before = useRef(stage);
  useEffect(() => {
    if (before.current !== stage) focus(heading.current);
    before.current = stage;
  }, [stage]);

  /**
   * Saves what `change` makes of what the hub has now: what this page read can
   * be old, and the hub takes the goal and the answer about the total together.
   * `null` changes nothing, and `changed` asks the person to look first.
   */
  const save = async (
    of: "goal" | "total",
    change: (now: Raising) => { goal: Wish["goal"]; total_public?: boolean } | "changed" | null,
  ) => {
    setAsking(true);
    setProblem(null);
    const now = await api.readRaising();
    const wish = now.ok ? change(now.value) : null;
    if (wish === "changed") {
      await again();
      setAsking(false);
      return setProblem({ of, problem: { kind: "payment", code: "goal_changed" } });
    }
    const saved =
      now.ok && wish
        ? await api.raise({ total_public: now.value.total_public ?? false, ...wish })
        : now;
    const code = !saved.ok && saved.problem.kind === "payment" ? saved.problem.code : null;
    // On another device it ended, or another one began: the form is about neither.
    const other = code === "goal_ended" || code === "goal_open";
    if (saved.ok || other) await again();
    setAsking(false);
    if (!saved.ok) setProblem({ of, problem: saved.problem });
    if (of === "goal" && (saved.ok || other)) {
      setEditing(false);
      close();
    }
  };
  const notice = (of: "goal" | "total") =>
    problem?.of === of && <ProblemNotice problem={problem.problem} testID={`${of}-problem`} />;
  const say = (id: "raised" | "sum", cents: number) =>
    intl.formatMessage(
      { id: `money.goal.${id}` },
      { of: whose, raised: euros(intl, cents), amount: euros(intl, goal?.amount ?? 0) },
    );
  const own = (
    id: "title" | "none" | "hidden" | "unable" | "endConfirm" | "sumMeans" | "counts" | "less",
  ) => intl.formatMessage({ id: `money.goal.${id}` }, { of: whose });

  return (
    <>
      {((isOwner && able && raising.goals_open) || goal) && (
        <Panel gap="lg" testID="goal">
          <View ref={heading} tabIndex={-1}>
            <Text variant="title" level={2}>
              {own("title")}
            </Text>
          </View>
          {goal === null ? (
            <Text>{own("none")}</Text>
          ) : (
            <>
              {goal.words != null && <Text>{goal.words}</Text>}
              <Text>{say("raised", goal.raised)}</Text>
              {goal.removed && (
                <>
                  <Text>{intl.formatMessage({ id: "money.goal.removed" })}</Text>
                  <PillButton
                    label={intl.formatMessage({ id: "money.goal.reasons" })}
                    {...linkTo("/decisions")}
                  />
                </>
              )}
              {!goal.public && <Text>{own("hidden")}</Text>}
              {goal.public && !able && <Text>{own("unable")}</Text>}
              {goal.public && able && !raising.goals_open && (
                <Text>{intl.formatMessage({ id: "money.goal.closed" })}</Text>
              )}
            </>
          )}
          {!confirming && notice("goal")}
          {editing ? (
            <GoalForm
              key={goal?.id}
              {...{ goal, asking, whose }}
              onSave={(wish, touched) =>
                void save("goal", ({ goal }) => {
                  const theirs = goal?.id === wish.id ? goal.words : null;
                  const isNew = theirs != null && !known.current.includes(theirs);
                  known.current.push(theirs, wish.words);
                  if (isNew && wish.words != null && wish.words !== theirs) return "changed";
                  const kept = !touched && goal?.id === wish.id && { public: goal.public };
                  return { goal: { ...wish, ...kept } };
                })
              }
              onCancel={() => {
                // What was sent can have arrived although its answer did not.
                if (problem) void again();
                setProblem(null);
                setEditing(false);
              }}
            />
          ) : (
            isOwner && (
              <PillButton
                label={intl.formatMessage({ id: goal ? "money.goal.change" : "money.goal.set" })}
                disabled={asking || confirming}
                onPress={() => {
                  setProblem(null);
                  known.current = [goal?.words];
                  setEditing(true);
                }}
              />
            )
          )}
          {isOwner && goal !== null && !editing && !confirming && (
            <PillButton
              ref={trigger}
              label={intl.formatMessage({ id: "money.goal.end" })}
              disabled={asking}
              onPress={ask}
            />
          )}
          {confirming && (
            <Confirm
              question={own("endConfirm")}
              confirmLabel={intl.formatMessage({ id: "money.goal.end" })}
              cancelLabel={intl.formatMessage({ id: "common.back" })}
              onConfirm={() =>
                // It asked about this goal, and not about one that began since.
                void save("goal", (now) => (now.goal?.id === goal?.id ? { goal: null } : null))
              }
              onCancel={cancel}
              busy={asking}
              refused={notice("goal")}
              inScroll
            />
          )}
        </Panel>
      )}
      {(!onlyPays || raising.total_public === true) && (
        <Panel gap="lg">
          <Text variant="title" level={2}>
            {intl.formatMessage({ id: "money.goal.sumTitle" })}
          </Text>
          <Text>{say("sum", raising.total)}</Text>
          {isOwner && (
            <Choices
              testID="total"
              question={intl.formatMessage({ id: "money.goal.sumQuestion" })}
              description={[own("sumMeans")]}
            >
              {[true, false].map((shown) => (
                <PillButton
                  key={`${shown}`}
                  label={intl.formatMessage({ id: shown ? "money.yes" : "money.no" })}
                  variant={raising.total_public === shown ? "primary" : "outline"}
                  active={raising.total_public === shown}
                  disabled={asking}
                  onPress={() =>
                    void save("total", ({ goal }) => ({
                      goal: goal ? { id: goal.id, amount: goal.amount, public: goal.public } : null,
                      total_public: shown,
                    }))
                  }
                />
              ))}
            </Choices>
          )}
          {notice("total")}
          {(["counts", "less"] as const).map((id) => (
            <Text key={id} variant="caption" tone="muted">
              {own(id)}
            </Text>
          ))}
        </Panel>
      )}
      {raising.shown && <RaisedView raised={raising.shown} titled="money.raised.own" />}
    </>
  );
}

/** Sets a goal, or changes the words of `goal` and whether others see it. */
function GoalForm({
  goal,
  whose,
  asking,
  onSave,
  onCancel,
}: {
  goal: Raising["goal"] | null;
  whose: Props["of"];
  asking: boolean;
  /** `touched`: the person changed whether others see it. */
  onSave: (goal: NonNullable<Wish["goal"]>, touched: boolean) => void;
  onCancel: () => void;
}) {
  const intl = useIntl();
  // One id for each form, so that a repeat after a lost answer sets no second goal.
  const [id] = useState(() => goal?.id ?? newCreationKey());
  const [text, setText] = useState("");
  // What the person left alone follows the goal, which can change on another device.
  const [typed, setTyped] = useState<string | null>(null);
  const words = typed ?? goal?.words ?? "";
  const before = goal?.public ?? true;
  const [chosen, setChosen] = useState<boolean | null>(null);
  const shown = chosen ?? before;
  const amount = goal?.amount ?? centsOf(text);
  const small = amount === null || amount < SMALLEST;
  const wrong = checkBio(words) !== null;
  const changed = words !== (goal?.words ?? "");
  const least = { amount: euros(intl, SMALLEST) };
  return (
    <>
      {!goal && <Text>{intl.formatMessage({ id: "money.goal.less" }, { of: whose })}</Text>}
      {!goal && (
        <TextField
          testID="goal-amount"
          label={intl.formatMessage({ id: "money.give.amount" })}
          value={text}
          onChangeText={setText}
          inputMode="decimal"
          autoComplete="off"
          hint={intl.formatMessage({ id: "money.goal.limits" }, least)}
          {...(small &&
            text.trim() !== "" && {
              error: intl.formatMessage({ id: "money.goal.outside" }, least),
            })}
          disabled={asking}
        />
      )}
      <TextField
        testID="goal-words"
        label={intl.formatMessage({ id: "money.goal.words" })}
        value={words}
        onChangeText={setTyped}
        multiline
        hint={intl.formatMessage({ id: "money.goal.wordsHint" })}
        {...(wrong && { error: intl.formatMessage({ id: "money.error.goalWords" }) })}
        disabled={asking}
      />
      <Checkbox
        label={intl.formatMessage({ id: "money.goal.public" }, { of: whose })}
        checked={shown}
        onChange={(on) => setChosen(on === before ? null : on)}
        disabled={asking}
      />
      {shown && !goal?.public && (
        <Text>{intl.formatMessage({ id: "money.goal.means" }, { of: whose })}</Text>
      )}
      <PillButton
        variant="primary"
        label={intl.formatMessage({ id: "money.goal.save" })}
        disabled={asking || small || wrong || words.trim() === ""}
        onPress={() => {
          if (amount === null) return;
          onSave({ id, amount, public: shown, ...(changed && { words }) }, chosen !== null);
        }}
      />
      <PillButton
        label={intl.formatMessage({ id: "common.cancel" })}
        disabled={asking}
        onPress={onCancel}
      />
    </>
  );
}
