// The page "Orders": a form that enters an order of an authority from its
// mail, above every order entered so far, each with the answer the authority
// is owed. What is typed lives in the form's
// state alone and goes with the screen.

import { createApiClient } from "@whitespace/api-client";
import { type StaffClient, systemClock } from "@whitespace/crypto";
import {
  Checkbox,
  Notice,
  Panel,
  PillButton,
  Text,
  TextField,
  useTheme,
  webElement,
} from "@whitespace/ui";
import { router } from "expo-router";
import { type ComponentRef, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { useDevice } from "../../device/DeviceProvider";
import type { Hub } from "../../device/hub";
import { useText } from "../../i18n";
import { answerIn, answerSentOf, answerStateOf, claimsAbsence } from "../../moderation/answer";
import { noStore, Quoted } from "../../moderation/content";
import { RULES } from "../../moderation/decision";
import { Choice, SendControls, useSending } from "../../moderation/form";
import {
  bodyOf,
  type Draft,
  EMPTY_DRAFT,
  endSentOf,
  errorAt,
  type Field,
  KINDS,
  type Letter,
  letterErrorAt,
  letterSentOf,
  linesOf,
  type NamedContent,
  type NewOrder,
  type NewSilence,
  namedBy,
  questionOf,
  sentOf,
  silenceOf,
  silenceOpen,
  timeText,
  wrongIn,
} from "../../moderation/order";
import { OrderPanel } from "../../moderation/orders";
import { type OrderView, plain, when, word } from "../../moderation/words";
import { CopyButton } from "../../screens/CopyButton";
import { Heading } from "../../screens/Heading";
import { type Refusal, readsMeAgain, refusalOf } from "../../staff/refusal";

export default function Orders() {
  const t = useText();
  const { step } = useDevice();
  // A new object reads the orders again from the first page.
  const [entered, setEntered] = useState({});
  if (step.kind !== "signed_in") return null;
  return (
    <>
      <Heading>{t("orders.title")}</Heading>
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          role="link"
          href="/moderation"
          onPress={() => router.navigate("/moderation")}
          label={t("case.back")}
        />
      </View>
      <OrderForm client={step.client} hub={step.hub} onEntered={() => setEntered({})} />
      <EnteredOrders client={step.client} me={step.me.staff} entered={entered} />
    </>
  );
}

/** What `links` name, with the account of each profile, or why one of these is not known. */
async function namedIn(
  links: string,
  client: StaffClient,
  hub: Hub,
): Promise<NamedContent[] | "orders.error.profile" | Refusal> {
  const { readingPasses } = client;
  const reader = createApiClient({ baseUrl: hub.baseUrl, fetch: noStore, readingPasses });
  const content: NamedContent[] = [];
  for (const line of linesOf(links)) {
    const named = namedBy(line);
    if (named === null) continue;
    if (!("handle" in named)) {
      content.push(named);
      continue;
    }
    const read = await reader.get("/profiles/{handle}", { path: named });
    if (read.ok) content.push({ account: read.data.account });
    else {
      const { error } = read;
      const missing = error.kind === "problem" && error.is("profile_not_found");
      return missing ? "orders.error.profile" : refusalOf(error);
    }
  }
  return content;
}

function OrderForm({
  client,
  hub,
  onEntered,
}: {
  client: StaffClient;
  hub: Hub;
  onEntered: () => void;
}) {
  const t = useText();
  const theme = useTheme();
  const { announce } = useDevice();
  const [draft, setDraft] = useState<Draft>(EMPTY_DRAFT);
  const [errors, setErrors] = useState<readonly Field[]>([]);
  const [done, setDone] = useState(false);
  // While the hub looks up the profiles the links name.
  const [looking, setLooking] = useState(false);
  const success = useRef<ComponentRef<typeof View>>(null);
  const sending = useSending((body: NewOrder, signal) => client.enterOrder(body, signal), sentOf, {
    done: () => {
      announce("orders.done");
      setDone(true);
      setDraft(EMPTY_DRAFT);
      sending.reset();
      onEntered();
    },
    first: () => undefined,
    field: (field) => setErrors([field]),
  });
  useEffect(() => {
    if (done) webElement(success.current)?.focus();
  }, [done]);
  const locked = looking || sending.stage.kind !== "editing";
  const change = (next: Partial<Draft>) => {
    setDraft({ ...draft, ...next });
    setErrors(errors.filter((field) => !(field in next)));
    setDone(false);
    sending.clear();
  };
  const ask = async () => {
    setDone(false);
    const wrong = wrongIn(draft);
    setErrors(wrong);
    if (wrong.length > 0 || looking) return;
    setLooking(true);
    const content = await namedIn(draft.links, client, hub).finally(() => setLooking(false));
    if (typeof content === "string") return sending.back(content);
    const body = bodyOf(draft, content);
    if (body !== null) sending.ask(body);
  };
  const errorOf = (field: Field) => {
    const error = errorAt(field, errors);
    return error === undefined ? undefined : t(error);
  };
  const text = (
    field: Exclude<Field, "kind" | "category">,
    label: string,
    hint?: string,
    multiline = false,
  ) => {
    const error = errorOf(field);
    return (
      <TextField
        testID={`order-${field}`}
        label={label}
        {...(hint !== undefined && { hint })}
        {...(error !== undefined && { error })}
        value={draft[field]}
        onChangeText={(value) => change({ [field]: value })}
        multiline={multiline}
        autoCorrect={false}
        disabled={locked}
      />
    );
  };
  return (
    <Panel>
      <View style={{ gap: theme.space.lg }}>
        <Text variant="title" level={2}>
          {t("orders.enter")}
        </Text>
        <Text>{t("orders.real")}</Text>
        <Text>{t("orders.not_here")}</Text>
        {done && (
          <View ref={success} tabIndex={-1}>
            <Text>{t("orders.done")}</Text>
          </View>
        )}
        <Choice
          label={t("orders.kind")}
          options={KINDS.map((value) => ({ value, label: t(`orders.kind_${value}`) }))}
          chosen={draft.kind}
          onChoose={(kind) => change({ kind })}
          error={errorOf("kind")}
          disabled={locked}
        />
        {text("authority", t("order.authority"), t("orders.authority_hint"))}
        {text("country", t("orders.country"), t("orders.country_hint"))}
        <Checkbox
          label={t("order.cross_border")}
          checked={draft.crossBorder}
          onChange={(crossBorder) => change({ crossBorder })}
          disabled={locked}
        />
        {text("reference", t("order.reference"))}
        {text("legalBasis", t("order.legal_basis"), t("orders.legal_basis_hint"))}
        {text("received", t("orders.received"), t("orders.received_hint"))}
        {draft.kind === "content" && (
          <>
            {text("deadline", t("orders.deadline"), t("orders.deadline_hint"))}
            <Choice
              label={t("orders.category")}
              options={RULES.map((value) => ({ value, label: t(`category.${value}`) }))}
              chosen={draft.category}
              onChoose={(category) => change({ category })}
              error={errorOf("category")}
              disabled={locked}
            />
          </>
        )}
        {text("links", t("orders.links"), t("orders.links_hint"), true)}
        {text("territory", t("order.territory"), t("orders.person_reads"), true)}
        {text("redress", t("order.redress"), t("orders.person_reads"), true)}
        {text("silentUntil", t("orders.silence"), t("orders.silence_hint"))}
        {looking && <Text>{t("loading")}</Text>}
        <SendControls
          sending={sending}
          question={(body) => questionOf(t, body)}
          words={{
            submit: "orders.submit",
            confirm: "orders.confirm",
            sending: "orders.sending",
            lost: "orders.lost",
          }}
          values={{}}
          onSubmit={() => void ask()}
        />
      </View>
    </Panel>
  );
}

interface List {
  readonly orders: readonly OrderView[];
  readonly next: string | null;
  /** The read of the page after `orders`: done, under way, or why it failed. */
  readonly read: "done" | "loading" | Refusal;
}

/** Every order entered, the last first, with who entered it and a way to each case. */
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
  const theme = useTheme();
  const { readMe } = useDevice();
  const [list, setList] = useState<List>({ orders: [], next: null, read: "loading" });
  const abort = useRef(new AbortController());
  const readAfter = useCallback(
    async (cursor: string | null) => {
      const { signal } = abort.current;
      // The list as it stands then: an answer can be noted while a page is read.
      setList(({ orders }) => ({
        orders: cursor === null ? [] : orders,
        next: cursor,
        read: "loading",
      }));
      const answer = await client.orders(cursor ?? undefined, signal);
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
  const change = (view: OrderView) =>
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
      <Text>{t("orders.entered_facts")}</Text>
      {orders.map((view) => (
        <View key={view.order_id} style={{ gap: theme.space.sm }}>
          <OrderPanel view={view} now={null} />
          <OrderedContent content={view.content} />
          <OrderAnswer client={client} me={me} view={view} onAnswered={change} />
          <OrderSilence
            // Another day starts anew from there.
            key={view.silent_until ?? 0}
            client={client}
            view={view}
            onChanged={change}
          />
          <OrderEnd client={client} view={view} onEnded={change} />
        </View>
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

/**
 * Whether the authority has the answer to an order, and the words of the answer
 * for the moderator's mail. Whoever did not enter the order can say instead
 * that no authority ordered this, also after an answer.
 */
function OrderAnswer({
  client,
  me,
  view,
  onAnswered,
}: {
  client: StaffClient;
  me: string;
  view: OrderView;
  onAnswered: (view: OrderView) => void;
}) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const [shown, setShown] = useState<"answer" | "forged" | null>(null);
  const spot = useRef<ComponentRef<typeof View>>(null);
  const pressed = useRef(false);
  const show = (next: typeof shown) => {
    pressed.current = true;
    setShown(next);
  };
  const state = answerStateOf(view);
  // Each step takes the button that was pressed away, so focus goes to what stands there now.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `shown` and `state` are the steps.
  useEffect(() => {
    if (pressed.current) webElement(spot.current)?.focus();
  }, [shown, state]);
  const said = { at: when(intl, view.answered_at ?? 0), staff: view.answered_by ?? "" };
  const say = (forged: boolean) => (
    <SayAnswered
      client={client}
      view={view}
      forged={forged}
      onAnswered={(answered) => {
        show(null);
        onAnswered(answered);
      }}
    />
  );
  return (
    <View ref={spot} tabIndex={-1} testID="order-answer" style={{ gap: theme.space.sm }}>
      <Text>
        {state === "answered" ? t("orders.answered", said) : t(`orders.answer_${state}`)}
        {view.not_an_order && ` ${t("orders.answer_forged_by", said)}`}
      </Text>
      {(state === "due" || state === "answered") && (
        <>
          {shown === "answer" ? (
            <Panel>
              <AnswerText view={view} />
              {state === "due" && say(false)}
            </Panel>
          ) : (
            <View style={{ alignItems: "flex-start" }}>
              <PillButton
                label={t(state === "due" ? "orders.answer_show" : "orders.answer_again")}
                onPress={() => show("answer")}
              />
            </View>
          )}
          {shown === "forged" ? (
            <Panel>
              <Text>{t("orders.forged_hint")}</Text>
              {say(true)}
            </Panel>
          ) : (
            view.staff !== me &&
            view.ended == null && (
              <View style={{ alignItems: "flex-start" }}>
                <PillButton label={t("orders.forged")} onPress={() => show("forged")} />
              </View>
            )
          )}
        </>
      )}
    </View>
  );
}

/** The answer to an order in both languages, to copy, and what to check before it goes out. */
function AnswerText({ view }: { view: OrderView }) {
  const t = useText();
  const [german, english] = [answerIn("de", view), answerIn("en", view)];
  return (
    <>
      {claimsAbsence(view) && <Notice text={t("orders.answer_not_public")} />}
      <Text>{t("orders.answer_hint")}</Text>
      <Quoted label={t("orders.answer_de")} text={german} />
      <Quoted label={t("orders.answer_en")} text={english} />
      <CopyButton
        text={`${german}\n\n\n${english}`}
        action="orders.answer_copy"
        copied="orders.answer_copied"
        failed="orders.answer_not_copied"
      />
    </>
  );
}

/** The button that says that the answer is sent, or with `forged` that no authority ordered this. */
function SayAnswered({
  client,
  view,
  forged,
  onAnswered,
}: {
  client: StaffClient;
  view: OrderView;
  forged: boolean;
  onAnswered: (view: OrderView) => void;
}) {
  const t = useText();
  const { announce } = useDevice();
  const sending = useSending(
    (notAnOrder: boolean, signal) => client.answerOrder(view.order_id, notAnOrder, signal),
    answerSentOf,
    {
      done: (answered: OrderView) => {
        announce(answered.not_an_order ? "orders.forged_done" : "orders.answer_done");
        onAnswered(answered);
      },
      first: () => undefined,
      field: () => undefined,
    },
  );
  return (
    <SendControls
      sending={sending}
      question={() =>
        forged
          ? t("orders.forged_question")
          : t("orders.answer_question", { authority: plain(view.order.authority) })
      }
      words={{
        submit: forged ? "orders.forged" : "orders.answer_sent",
        confirm: forged ? "orders.forged_confirm" : "orders.answer_confirm",
        sending: "orders.answer_sending",
        lost: "orders.answer_lost",
      }}
      values={{}}
      onSubmit={() => sending.ask(forged)}
    />
  );
}

/**
 * A way to say that a letter of the authority changes until when nobody tells
 * the person, while that can change.
 */
function OrderSilence({
  client,
  view,
  onChanged,
}: {
  client: StaffClient;
  view: OrderView;
  onChanged: (view: OrderView) => void;
}) {
  const t = useText();
  const intl = useIntl();
  const { announce } = useDevice();
  const until = view.silent_until ?? null;
  const [letter, setLetter] = useState<Letter | null>(null);
  const [errors, setErrors] = useState<readonly (keyof Letter)[]>([]);
  const form = useRef<ComponentRef<typeof View>>(null);
  const sending = useSending(
    (body: NewSilence, signal) => client.silenceOrder(view.order_id, body, signal),
    letterSentOf,
    {
      done: (changed: OrderView) => {
        announce("orders.silence_done");
        setLetter(null);
        sending.reset();
        onChanged(changed);
      },
      first: () => undefined,
      field: (field) => setErrors([field]),
    },
  );
  const open = letter !== null;
  useEffect(() => {
    if (open) webElement(form.current)?.focus();
  }, [open]);
  if (!silenceOpen(view, systemClock())) return null;
  if (letter === null) {
    return (
      <View style={{ alignItems: "flex-start" }}>
        <PillButton
          label={t(until === null ? "orders.silence_set" : "orders.silence_change")}
          onPress={() => setLetter({ until: until === null ? "" : timeText(until), reference: "" })}
        />
      </View>
    );
  }
  const text = (field: keyof Letter, label: string, hint?: string) => {
    const error = letterErrorAt(field, errors);
    return (
      <TextField
        testID={`silence-${field}`}
        label={label}
        {...(hint !== undefined && { hint })}
        {...(error !== undefined && { error: t(error) })}
        value={letter[field]}
        onChangeText={(value) => {
          setLetter({ ...letter, [field]: value });
          setErrors(errors.filter((wrong) => wrong !== field));
          sending.clear();
        }}
        autoCorrect={false}
        disabled={sending.stage.kind !== "editing"}
      />
    );
  };
  const ask = () => {
    const body = silenceOf(letter);
    if ("silent_until" in body) sending.ask(body);
    else setErrors(body);
  };
  return (
    <Panel gap="lg">
      <View ref={form} tabIndex={-1}>
        <Text>{t("orders.silence_letter")}</Text>
      </View>
      {text("until", t("orders.silence"), t("orders.silence_letter_hint"))}
      {text("reference", t("orders.silence_reference"))}
      <SendControls
        sending={sending}
        question={({ silent_until }) =>
          t("orders.silence_question", {
            over: silent_until > systemClock() ? "no" : "yes",
            until: when(intl, silent_until),
          })
        }
        words={{
          submit: "orders.silence_submit",
          confirm: "orders.silence_confirm",
          sending: "orders.answer_sending",
          lost: "orders.answer_lost",
        }}
        values={{}}
        onSubmit={ask}
      />
    </Panel>
  );
}

type NewOrderEnd = Parameters<StaffClient["endOrder"]>[1];

/** A way to say that the order no longer holds, once. */
function OrderEnd({
  client,
  view,
  onEnded,
}: {
  client: StaffClient;
  view: OrderView;
  onEnded: (view: OrderView) => void;
}) {
  const t = useText();
  const { announce } = useDevice();
  const [draft, setDraft] = useState<Partial<NewOrderEnd> | null>(null);
  const [missing, setMissing] = useState(false);
  const [said, setSaid] = useState(false);
  const form = useRef<ComponentRef<typeof View>>(null);
  const sending = useSending(
    (body: NewOrderEnd, signal) => client.endOrder(view.order_id, body, signal),
    endSentOf,
    {
      done: (ended: OrderView) => {
        announce("orders.end_done");
        setSaid(true);
        onEnded(ended);
      },
      first: () => undefined,
      field: () => undefined,
    },
  );
  const open = draft !== null;
  // The button that was pressed goes with the form, so focus goes to what stands there now.
  // biome-ignore lint/correctness/useExhaustiveDependencies: `said` is a step.
  useEffect(() => {
    if (open) webElement(form.current)?.focus();
  }, [open, said]);
  if (said) {
    return (
      <View ref={form} tabIndex={-1} testID="order-end">
        <Text>{t("orders.end_done")}</Text>
      </View>
    );
  }
  if (view.not_an_order || view.ended != null) return null;
  if (draft === null) {
    return (
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={t("orders.end")} onPress={() => setDraft({})} />
      </View>
    );
  }
  const { ended, keep = false } = draft;
  const locked = sending.stage.kind !== "editing";
  const change = (next: Partial<NewOrderEnd>) => {
    setDraft({ ...draft, ...next });
    setMissing(false);
    sending.clear();
  };
  return (
    <Panel gap="lg">
      <View ref={form} tabIndex={-1}>
        <Text>{t("orders.end_hint")}</Text>
      </View>
      <Choice
        label={t("orders.end_why")}
        options={(["withdrawn", "violation_found"] as const).map((value) => ({
          value,
          label: t(`orders.end_${value}`),
        }))}
        chosen={ended ?? null}
        onChoose={(value) => change({ ended: value })}
        error={missing ? t("orders.end_missing") : undefined}
        disabled={locked}
      />
      {view.order.kind === "terrorist" && (
        <Checkbox
          label={t("orders.end_keep")}
          checked={keep}
          onChange={(value) => change({ keep: value })}
          disabled={locked}
        />
      )}
      <SendControls
        sending={sending}
        question={(body) => t("orders.end_question", { keep: body.keep ? "yes" : "no" })}
        words={{
          submit: "orders.end_submit",
          confirm: "orders.end_confirm",
          sending: "orders.answer_sending",
          lost: "orders.answer_lost",
        }}
        values={{}}
        onSubmit={() => (ended === undefined ? setMissing(true) : sending.ask({ ended, keep }))}
      />
    </Panel>
  );
}

/** A way to the case of each piece of content, why some were not followed, and how many have none. */
function OrderedContent({ content }: { content: OrderView["content"] }) {
  const t = useText();
  const theme = useTheme();
  const cases = content.flatMap(({ case_id }) => case_id ?? []);
  const unfollowed = new Set(content.flatMap(({ not_followed }) => not_followed ?? []));
  return (
    <>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {cases.map((caseId) => (
          <PillButton
            key={caseId}
            role="link"
            href={`/moderation/${caseId}`}
            onPress={() =>
              router.navigate({ pathname: "/moderation/[caseId]", params: { caseId } })
            }
            label={t("orders.case", { case: caseId.slice(0, 8) })}
          />
        ))}
      </View>
      {[...unfollowed].map((reason) => (
        <Text key={reason}>
          {t("orders.not_followed", { reason: word(t, "not_followed", reason) })}
        </Text>
      ))}
      {cases.length < content.length && (
        <Text>{t("orders.without_case", { count: content.length - cases.length })}</Text>
      )}
    </>
  );
}
