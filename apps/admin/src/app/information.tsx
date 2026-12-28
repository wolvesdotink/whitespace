// The page "Orders for information", for owners: a form that enters an order of
// an authority for information about a person, above every such order with what
// went out for it, the answer the authority is owed, and a way to tell the
// person. Nothing here looks up an account.

import { type StaffClient, systemClock } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import { useText } from "../i18n";
import { answerSentOf } from "../moderation/answer";
import { Quoted } from "../moderation/content";
import { SendControls, useSending } from "../moderation/form";
import {
  answerIn,
  bodyOf,
  canBeNone,
  commandOf,
  type Draft,
  EMPTY_DRAFT,
  errorAt,
  type Field,
  type InformationOrderView,
  leftToDo,
  type NewInformationOrder,
  noneSentOf,
  readOrder,
  sameAnswer,
  sentOf,
  tellSentOf,
} from "../moderation/information";
import { SilenceForm } from "../moderation/SilenceForm";
import { plain, when } from "../moderation/words";
import { CopyButton } from "../screens/CopyButton";
import { Heading } from "../screens/Heading";
import { type Refusal, readsMeAgain, refusalOf } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";

export default function Information() {
  const t = useText();
  const { step } = useDevice();
  // A new object reads the orders again from the first page.
  const [entered, setEntered] = useState({});
  if (step.kind !== "signed_in") return null;
  const allowed = sectionsFor(step.me.permissions).some(({ href }) => href === "/information");
  return (
    <>
      <Heading>{t("information.title")}</Heading>
      {allowed ? (
        <>
          <OrderForm client={step.client} onEntered={() => setEntered({})} />
          <EnteredOrders client={step.client} me={step.me.staff} entered={entered} />
        </>
      ) : (
        <Text>{t("information.not_in_role")}</Text>
      )}
    </>
  );
}

function OrderForm({ client, onEntered }: { client: StaffClient; onEntered: () => void }) {
  const t = useText();
  const theme = useTheme();
  const { announce } = useDevice();
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const [errors, setErrors] = useState<readonly Field[]>([]);
  const [done, setDone] = useState(false);
  const success = useRef<ComponentRef<typeof View>>(null);
  const sending = useSending(
    (body: NewInformationOrder, signal) => client.enterInformationOrder(body, signal),
    sentOf,
    {
      done: () => {
        announce("information.done");
        setDone(true);
        setDraft(EMPTY_DRAFT);
        sending.reset();
        onEntered();
      },
      first: () => undefined,
      field: (field) => setErrors([field]),
    },
  );
  useEffect(() => {
    if (done) webElement(success.current)?.focus();
  }, [done]);
  const ask = () => {
    setDone(false);
    const body = bodyOf(draft);
    if ("order" in body) sending.ask(body);
    else setErrors(body);
  };
  const text = (field: Field, label: string, hint?: string, multiline = false) => {
    const error = errorAt(field, errors);
    return (
      <TextField
        testID={`information-${field}`}
        label={label}
        {...(hint !== undefined && { hint })}
        {...(error !== undefined && { error: t(error) })}
        value={draft[field]}
        onChangeText={(value) => {
          setDraft({ ...draft, [field]: value });
          setErrors(errors.filter((wrong) => wrong !== field));
          setDone(false);
          sending.clear();
        }}
        multiline={multiline}
        autoCorrect={false}
        disabled={sending.stage.kind !== "editing"}
      />
    );
  };
  return (
    <Panel>
      <View style={{ gap: theme.space.lg }}>
        <Text variant="title" level={2}>
          {t("orders.enter")}
        </Text>
        <Text>{t("information.real")}</Text>
        <Text>{t("information.no_names")}</Text>
        {done && (
          <View ref={success} tabIndex={-1}>
            <Text>{t("information.done")}</Text>
          </View>
        )}
        {text("authority", t("order.authority"), t("orders.authority_hint"))}
        {text("country", t("orders.country"), t("orders.country_hint"))}
        {text("reference", t("order.reference"))}
        {text("legalBasis", t("order.legal_basis"), t("orders.legal_basis_hint"))}
        {text("received", t("orders.received"), t("information.time_hint"))}
        {text("deadline", t("orders.deadline"), t("orders.deadline_hint"))}
        {text("redress", t("order.redress"), t("orders.person_reads"), true)}
        {text("silentUntil", t("orders.silence"), t("information.silence_hint"))}
        <SendControls
          sending={sending}
          question={({ order }) =>
            t("information.question", { authority: order.authority, reference: order.reference })
          }
          words={{
            submit: "orders.submit",
            confirm: "orders.confirm",
            sending: "orders.sending",
            lost: "orders.lost",
          }}
          values={{}}
          onSubmit={ask}
        />
      </View>
    </Panel>
  );
}

interface List {
  readonly orders: readonly InformationOrderView[];
  readonly next: string | null;
  /** The read of the page after `orders`: done, under way, or why it failed. */
  readonly read: "done" | "loading" | Refusal;
}

/** Every order for information, the last first. */
function EnteredOrders({
  client,
  me,
  entered,
}: {
  client: StaffClient;
  me: string;
  entered: object;
}) {
  const t = useText();
  const { readMe } = useDevice();
  const [list, setList] = useState<List>({ orders: [], next: null, read: "loading" });
  const abort = useRef(new AbortController());
  const readAfter = useCallback(
    async (cursor: string | null) => {
      const { signal } = abort.current;
      setList(({ orders }) => ({
        orders: cursor === null ? [] : orders,
        next: cursor,
        read: "loading",
      }));
      const answer = await client.informationOrders(cursor ?? undefined, signal);
      if (signal.aborted) return;
      if (answer.ok) {
        const { orders, next_cursor } = answer.data;
        return setList((list) => ({
          orders: [...list.orders, ...orders],
          next: next_cursor ?? null,
          read: "done",
        }));
      }
      const read = refusalOf(answer.error);
      setList((list) => ({ ...list, read }));
      if (readsMeAgain(read)) void readMe();
    },
    [client, readMe],
  );
  // biome-ignore lint/correctness/useExhaustiveDependencies: `entered` starts a new read.
  useEffect(() => {
    abort.current = new AbortController();
    void readAfter(null);
    return () => abort.current.abort();
  }, [readAfter, entered]);
  const change = (view: InformationOrderView) =>
    setList((list) => ({
      ...list,
      orders: list.orders.map((order) => (order.order_id === view.order_id ? view : order)),
    }));
  const { orders, next, read } = list;
  return (
    <>
      <Text variant="title" level={2}>
        {t("orders.entered")}
      </Text>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          label={t("information.reload")}
          disabled={read === "loading"}
          onPress={() => void readAfter(null)}
        />
      </View>
      {orders.map((view) => (
        <InformationPanel
          key={view.order_id}
          client={client}
          me={me}
          view={view}
          onChanged={change}
        />
      ))}
      {read === "loading" && <Text>{t("loading")}</Text>}
      {read === "done" && orders.length === 0 && <Text>{t("orders.none")}</Text>}
      {read !== "loading" && read !== "done" && (
        <Notice
          text={t(read)}
          action={{ label: t("moderation.retry"), onPress: () => void readAfter(next) }}
        />
      )}
      {read === "done" && next !== null && (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton label={t("log.more")} onPress={() => void readAfter(next)} />
        </View>
      )}
    </>
  );
}

interface OrderProps {
  readonly client: StaffClient;
  readonly me: string;
  readonly view: InformationOrderView;
  readonly onChanged: (view: InformationOrderView) => void;
}

/** What a step of one order needs: `name` names the order in the name of each button. */
interface StepProps extends OrderProps {
  readonly name: (label: string) => string;
  /** The hub holds what the owner did. The step goes, so focus moves to the order. */
  readonly onDone: (view: InformationOrderView) => void;
}

/** One order: the authority's words, what went out for it, and what is left to do. */
function InformationPanel(props: OrderProps) {
  const t = useText();
  const intl = useIntl();
  const { client, me, view, onChanged } = props;
  const { order } = view;
  const silent = view.silent_until ?? null;
  const left = leftToDo(view, systemClock());
  const spot = useRef<ComponentRef<typeof View>>(null);
  const [done, setDone] = useState(0);
  useEffect(() => {
    if (done > 0) webElement(spot.current)?.focus();
  }, [done]);
  const reference = plain(order.reference);
  const step: StepProps = {
    ...props,
    name: (label) => `${label} (${reference})`,
    onDone: (changed) => {
      onChanged(changed);
      setDone((times) => times + 1);
    },
  };
  const said = { at: when(intl, view.answered_at ?? 0), staff: view.answered_by ?? "" };
  return (
    <Panel gap="lg" testID="information-order">
      <View ref={spot} tabIndex={-1}>
        <Text variant="title" level={3}>
          {t("information.heading", { reference })}
        </Text>
      </View>
      <Text>
        {t("information.about", { received: when(intl, order.received_at) })}{" "}
        {order.deadline_at == null
          ? t("order.no_deadline")
          : t("order.deadline", { due: when(intl, order.deadline_at) })}
      </Text>
      <Quoted label={t("order.authority")} text={`${order.authority} (${order.country})`} />
      <Quoted label={t("order.reference")} text={order.reference} />
      <Quoted label={t("order.legal_basis")} text={order.legal_basis} />
      <Quoted label={t("order.redress")} text={order.redress} />
      {silent !== null && !view.not_an_order && (
        <Text>
          {t("information.silent", {
            over: silent > systemClock() ? "no" : "yes",
            until: when(intl, silent),
          })}
        </Text>
      )}
      {view.silence_reference != null && (
        <Quoted label={t("order.silence_reference")} text={view.silence_reference} />
      )}
      <Text variant="caption">
        {t("order.entered", { entered: when(intl, view.entered_at), staff: view.staff })}
      </Text>
      {view.given.map(({ account, given_at, sections }, place) => (
        <Text key={account ?? `deleted ${place}`}>
          {t("information.given", {
            at: when(intl, given_at),
            account: account ?? "none",
            sections: sections.join(", "),
          })}
        </Text>
      ))}
      {view.not_an_order ? (
        <Text>{`${t("orders.answer_not_needed")} ${t("orders.answer_forged_by", said)}`}</Text>
      ) : (
        view.answered_at != null && <Text>{t("orders.answered", said)}</Text>
      )}
      {left === "answer" && <Command {...step} />}
      {left === "answer" && <Answer {...step} />}
      {canBeNone(view, me) && <NoneOrdered {...step} />}
      {left === "tell" && <TellThem {...step} />}
      {view.told_at != null && (
        <Text>
          {t("information.told", { at: when(intl, view.told_at), staff: view.told_by ?? "" })}
        </Text>
      )}
      {left !== "done" && (
        <SilenceForm
          // Another day starts anew from there.
          key={silent ?? 0}
          until={silent}
          of="information"
          request={(body, signal) => client.silenceInformationOrder(view.order_id, body, signal)}
          name={step.name}
          onChanged={step.onDone}
        />
      )}
    </Panel>
  );
}

/** What to run on the server. */
function Command({ me, view, name }: StepProps) {
  const t = useText();
  const command = commandOf(view, me);
  return (
    <>
      <Text>{t("information.command_hint")}</Text>
      <Quoted label={t("information.command")} text={command} />
      <CopyButton
        text={command}
        action="information.command_copy"
        copied="information.command_copied"
        failed="orders.answer_not_copied"
        name={name}
      />
    </>
  );
}

/** Reads the order `view` anew. `null` once the screen is gone, or while a read is out. */
function useReadAgain(client: StaffClient, view: InformationOrderView) {
  const { readMe } = useDevice();
  const [reading, setReading] = useState(false);
  const out = useRef(false);
  const abort = useRef(new AbortController());
  useEffect(() => {
    abort.current = new AbortController();
    return () => abort.current.abort();
  }, []);
  const readAgain = async () => {
    if (out.current) return null;
    const { signal } = abort.current;
    out.current = true;
    setReading(true);
    const read = await readOrder(client, view.order_id, signal).finally(() => {
      out.current = false;
    });
    if (signal.aborted) return null;
    setReading(false);
    if (typeof read === "string" && readsMeAgain(read)) void readMe();
    return read;
  };
  return { reading, readAgain };
}

/**
 * The answer for the owner's mail, and the button that says that it is sent.
 * What went out for the order changes on the server, not on this page, and a
 * wrong answer to an authority cannot come back. So the page reads the order
 * anew before it shows the answer, and again before it takes it for sent.
 */
function Answer({ client, view, name, onChanged, onDone }: StepProps) {
  const t = useText();
  const { announce } = useDevice();
  const { reading, readAgain } = useReadAgain(client, view);
  const [shown, setShown] = useState(false);
  const [failed, setFailed] = useState<Refusal | null>(null);
  const spot = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    if (shown) webElement(spot.current)?.focus();
  }, [shown]);
  const sending = useSending(
    (_: InformationOrderView, signal) =>
      client.answerInformationOrder(view.order_id, false, signal),
    answerSentOf,
    {
      done: (answered: InformationOrderView) => {
        announce("orders.answer_done");
        onDone(answered);
      },
      first: () => undefined,
      field: () => undefined,
    },
  );
  const show = async () => {
    const read = await readAgain();
    if (read === null) return;
    setFailed(typeof read === "string" ? read : null);
    if (typeof read === "string") return;
    onChanged(read);
    setShown(true);
  };
  const ask = async () => {
    const read = await readAgain();
    if (read === null) return;
    if (typeof read === "string") return sending.back(read);
    onChanged(read);
    if (sameAnswer(view, read)) sending.ask(read);
    else sending.back("information.changed");
  };
  if (!shown) {
    return (
      <>
        {failed !== null && <Notice text={t(failed)} />}
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            label={t(reading ? "loading" : "orders.answer_show")}
            name={name(t(reading ? "loading" : "orders.answer_show"))}
            disabled={reading}
            onPress={() => void show()}
          />
        </View>
      </>
    );
  }
  const [german, english] = [answerIn("de", view), answerIn("en", view)];
  return (
    <>
      <View ref={spot} tabIndex={-1} testID="information-answer">
        <Text>{t("information.answer_hint")}</Text>
        <Quoted label={t("orders.answer_de")} text={german} />
        <Quoted label={t("orders.answer_en")} text={english} />
      </View>
      <CopyButton
        text={`${german}\n\n\n${english}`}
        action="orders.answer_copy"
        copied="orders.answer_copied"
        failed="orders.answer_not_copied"
        name={name}
      />
      {reading && <Text>{t("loading")}</Text>}
      <SendControls
        sending={sending}
        question={({ given }) =>
          t("information.answer_question", { given: given.length === 0 ? "no" : "yes" })
        }
        words={{
          submit: "orders.answer_sent",
          confirm: "orders.answer_confirm",
          sending: "orders.answer_sending",
          lost: "orders.answer_lost",
        }}
        values={{}}
        name={name}
        onSubmit={() => void ask()}
      />
    </>
  );
}

/** A way to say that no authority ordered this, also after an answer. */
function NoneOrdered({ client, view, name, onChanged, onDone }: StepProps) {
  const t = useText();
  const { announce } = useDevice();
  const { readAgain } = useReadAgain(client, view);
  const [open, setOpen] = useState(false);
  const spot = useRef<ComponentRef<typeof View>>(null);
  useEffect(() => {
    if (open) webElement(spot.current)?.focus();
  }, [open]);
  const sending = useSending(
    (_: InformationOrderView, signal) => client.answerInformationOrder(view.order_id, true, signal),
    noneSentOf,
    {
      done: (answered: InformationOrderView) => {
        announce("orders.forged_done");
        onDone(answered);
      },
      first: () => undefined,
      field: () => undefined,
    },
  );
  if (!open) {
    return (
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          label={t("orders.forged")}
          name={name(t("orders.forged"))}
          onPress={() => setOpen(true)}
        />
      </View>
    );
  }
  const reload = async () => {
    const read = await readAgain();
    if (read === null) return;
    if (typeof read === "string") return sending.back(read);
    sending.reset();
    onChanged(read);
  };
  return (
    <>
      <View ref={spot} tabIndex={-1}>
        <Text>{t("information.none_hint")}</Text>
      </View>
      <SendControls
        sending={sending}
        question={() => t("orders.forged_question")}
        words={{
          submit: "orders.forged",
          confirm: "orders.forged_confirm",
          sending: "orders.answer_sending",
          lost: "orders.answer_lost",
        }}
        values={{}}
        name={name}
        wayOut={(refusal) =>
          refusal === "information.not_none"
            ? { label: t("information.reload_one"), onPress: () => void reload() }
            : null
        }
        onSubmit={() => sending.ask(view)}
      />
    </>
  );
}

/** The button that tells the people whose data went out. */
function TellThem({ client, view, name, onDone }: StepProps) {
  const t = useText();
  const { announce } = useDevice();
  const sending = useSending(
    (_: InformationOrderView, signal) => client.tellInformationOrder(view.order_id, signal),
    tellSentOf,
    {
      done: (told: InformationOrderView) => {
        announce("information.tell_done");
        onDone(told);
      },
      first: () => undefined,
      field: () => undefined,
    },
  );
  return (
    <>
      <Text>{t("information.tell_hint")}</Text>
      <SendControls
        sending={sending}
        question={() => t("information.tell_question")}
        words={{
          submit: "information.tell",
          confirm: "information.tell_confirm",
          sending: "orders.answer_sending",
          lost: "orders.answer_lost",
        }}
        values={{}}
        name={name}
        onSubmit={() => sending.ask(view)}
      />
    </>
  );
}
