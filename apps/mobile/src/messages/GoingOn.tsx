import type { MessageId } from "@whitespace/i18n";
import { List, Notice, Panel, PillButton, Text } from "@whitespace/ui";
import { type ReactNode, useState } from "react";
import { type IntlShape, useIntl } from "react-intl";
import { Confirm, useConfirmation } from "../onboarding/Confirm";
import { AskingButton } from "./AskingButton";
import { listed, type NameOf, whyNotChanged, whyNotStarted } from "./group";
import type { Among } from "./lines";
import type { Asking, ConversationStore, GroupFailure, Leaving } from "./store";

/**
 * The way on for a group in which this device cannot: a new one with everybody
 * who belongs to it. Only a person starts one, since others can still go on in
 * the old one and add this device again (messaging protocol, section 8.10).
 */
export function GoOnAnew({
  store,
  id,
  nameOf,
  onDone,
}: {
  store: ConversationStore;
  id: string;
  nameOf: NameOf;
  /** `next`: the group to go on in, `id` itself if a member added this device again. */
  onDone: (next: string) => void;
}) {
  const intl = useIntl();
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<GroupFailure | null>(null);
  const start = async () => {
    setBusy(true);
    setFailure(null);
    const done = await store.replace(id);
    setBusy(false);
    if ("id" in done) onDone(done.id);
    else setFailure(done);
  };
  const nobody = failure?.failed === "not_reachable" || failure?.failed === "account_left";
  return (
    <>
      {failure === null ? (
        <Text variant="caption" tone="muted">
          {intl.formatMessage({ id: "messages.group.goOn.about" })}
        </Text>
      ) : (
        // It can say that the person has to wait after all.
        <Notice
          testID="group-failed"
          text={
            nobody
              ? intl.formatMessage({ id: "messages.group.error.nobody" })
              : whyNotStarted(failure, nameOf, intl)
          }
        />
      )}
      <AskingButton
        label={intl.formatMessage({ id: "messages.group.goOn" })}
        busy={busy}
        onPress={() => void start()}
      />
    </>
  );
}

/**
 * What this device knows of a conversation that says it takes the place of
 * another one. It never says that the account left out broke the old one:
 * whoever started the new one can lie about that.
 */
function factsOf(asking: Asking, { own, other, nameOf }: Among, intl: IntlShape): string[] {
  const { by, works, missing, without, unknown, founder } = asking;
  const say = (id: MessageId, who: readonly string[] = []) =>
    intl.formatMessage({ id }, { names: listed(who, nameOf) });
  return [
    by === null
      ? say("messages.asking.byNobody")
      : by === own
        ? say("messages.asking.byOwn")
        : say("messages.asking.by", [by]),
    say(
      !works
        ? "messages.asking.over"
        : other === null
          ? "messages.asking.works"
          : "messages.asking.worksDirect",
    ),
    ...(missing.length > 0 ? [say("messages.asking.missing", missing)] : []),
    ...(without === null ? [] : [say("messages.asking.without", [without])]),
    ...(unknown.length > 0 ? [say("messages.asking.unknown", unknown)] : []),
    ...(founder === undefined
      ? []
      : founder === null
        ? [say("messages.asking.noFounder")]
        : founder === own
          ? [say("messages.group.rulesOwn")]
          : [say("messages.asking.founder", [founder])]),
  ];
}

/**
 * Asks whether the person goes on in the conversation `id`, which is meant to
 * take the place of another one, with all that this device knows of it. Both
 * answers weigh the same, and nothing presses for one. With one other person
 * the second answer ends the conversation: the old one takes no message any
 * more, so to keep it alone would be to start anew with the same person.
 */
export function AskToGoOn({
  store,
  id,
  among,
  onAnswer,
}: {
  store: ConversationStore;
  id: string;
  among: Among;
  /** `on`: whether the person goes on in it. */
  onAnswer: (on: boolean) => void;
}) {
  const intl = useIntl();
  const [busy, setBusy] = useState(false);
  const [failure, setFailure] = useState<GroupFailure | null>(null);
  const declining = useConfirmation(id);
  const { other, nameOf } = among;
  const asking = store.question(id);
  if (asking === null) return null;
  const answer = async (on: boolean, only = false) => {
    setBusy(true);
    setFailure(null);
    const done = await (on ? store.goOn(id) : store.leave(id, only));
    setBusy(false);
    if ("id" in done) onAnswer(on);
    else setFailure(done);
  };
  const { others, alone } = store.leaving(id);
  const refused = failure !== null && (
    <Notice testID="group-failed" text={whyNotChanged(failure, "", intl)} />
  );
  return (
    <Panel gap="md" testID="asking">
      <Text>{intl.formatMessage({ id: "messages.asking.about" })}</Text>
      <List items={factsOf(asking, among, intl)} />
      {declining.confirming && other !== null ? (
        <Confirm
          question={intl.formatMessage({ id: "messages.endConfirm" }, { name: nameOf(other) })}
          confirmLabel={intl.formatMessage({ id: "messages.end" })}
          cancelLabel={intl.formatMessage({ id: "common.cancel" })}
          busy={busy}
          refused={refused}
          inScroll
          onConfirm={() => void answer(false)}
          onCancel={declining.cancel}
        />
      ) : declining.confirming ? (
        <LeaveQuestion
          // The one before counts also where it is over here: it can still bring the account back.
          leaving={{ others: Math.max(others, 1), alone }}
          own={among.founder === among.own}
          busy={busy}
          refused={refused}
          inScroll
          onLeave={(only) => void answer(false, only)}
          onCancel={declining.cancel}
        />
      ) : (
        <>
          {refused}
          <AskingButton
            label={intl.formatMessage({ id: "messages.asking.goOn" })}
            busy={busy}
            onPress={() => void answer(true)}
          />
          <PillButton
            ref={declining.trigger}
            label={intl.formatMessage({
              id: other === null ? "messages.asking.decline" : "messages.end",
            })}
            disabled={busy}
            onPress={declining.ask}
          />
        </>
      )}
    </Panel>
  );
}

/** Asks before a leave, and how far it goes where other conversations belong together with this one. */
export function LeaveQuestion({
  leaving: { others, alone },
  own,
  busy,
  refused,
  inScroll = false,
  onLeave,
  onCancel,
}: {
  leaving: Leaving;
  /** Whether this account started the group. */
  own: boolean;
  busy: boolean;
  refused: ReactNode;
  inScroll?: boolean;
  /** `only`: this one alone. */
  onLeave: (only: boolean) => void;
  onCancel: () => void;
}) {
  const intl = useIntl();
  const asks = { busy, refused, inScroll, onCancel };
  const cancelLabel = intl.formatMessage({ id: "common.cancel" });
  const all = {
    label: intl.formatMessage({ id: "messages.leaveBoth" }, { others }),
    onPress: () => onLeave(false),
  };
  if (others === 0) {
    const question = own ? "messages.group.leaveOwnConfirm" : "messages.group.leaveConfirm";
    return (
      <Confirm
        {...asks}
        question={intl.formatMessage({ id: question })}
        confirmLabel={intl.formatMessage({ id: "messages.group.leave" })}
        cancelLabel={cancelLabel}
        onConfirm={all.onPress}
      />
    );
  }
  if (!alone) {
    return (
      <Confirm
        {...asks}
        question={intl.formatMessage({ id: "messages.leaveTogether" }, { others, own })}
        confirmLabel={all.label}
        cancelLabel={cancelLabel}
        onConfirm={all.onPress}
      />
    );
  }
  return (
    <Confirm
      {...asks}
      question={intl.formatMessage({ id: "messages.leaveWhich" }, { others, own })}
      confirmLabel={intl.formatMessage({ id: "messages.leaveThis" })}
      cancelLabel={cancelLabel}
      further={[all]}
      onConfirm={() => onLeave(true)}
    />
  );
}
