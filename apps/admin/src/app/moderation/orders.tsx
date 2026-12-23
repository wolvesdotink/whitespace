// The page "Orders": a form that enters an order of an authority from its
// mail, above every order entered so far. What is typed lives in the form's
// state alone and goes with the screen.

import { createApiClient } from "@whitespace/api-client";
import type { StaffClient } from "@whitespace/crypto";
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
import { View } from "react-native";
import { useDevice } from "../../device/DeviceProvider";
import type { Hub } from "../../device/hub";
import { useText } from "../../i18n";
import { noStore } from "../../moderation/content";
import { RULES } from "../../moderation/decision";
import { Choice, SendControls, useSending } from "../../moderation/form";
import {
  bodyOf,
  type Draft,
  EMPTY_DRAFT,
  errorAt,
  type Field,
  KINDS,
  linesOf,
  type NamedContent,
  type NewOrder,
  namedBy,
  questionOf,
  sentOf,
  wrongIn,
} from "../../moderation/order";
import { OrderPanel } from "../../moderation/orders";
import { type OrderView, word } from "../../moderation/words";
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
      <EnteredOrders client={step.client} entered={entered} />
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
function EnteredOrders({ client, entered }: { client: StaffClient; entered: object }) {
  const t = useText();
  const theme = useTheme();
  const { readMe } = useDevice();
  const [list, setList] = useState<List>({ orders: [], next: null, read: "loading" });
  const abort = useRef(new AbortController());
  const readAfter = useCallback(
    async (orders: readonly OrderView[], cursor: string | null) => {
      const { signal } = abort.current;
      setList({ orders, next: cursor, read: "loading" });
      const answer = await client.orders(cursor ?? undefined, signal);
      if (signal.aborted) return;
      if (answer.ok) {
        const all = [...orders, ...answer.data.orders];
        return setList({ orders: all, next: answer.data.next_cursor ?? null, read: "done" });
      }
      const read = refusalOf(answer.error);
      setList({ orders, next: cursor, read });
      if (readsMeAgain(read)) void readMe();
    },
    [client, readMe],
  );
  // biome-ignore lint/correctness/useExhaustiveDependencies: `entered` starts a new read.
  useEffect(() => {
    abort.current = new AbortController();
    void readAfter([], null);
    return () => abort.current.abort();
  }, [readAfter, entered]);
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
        </View>
      ))}
      {read === "loading" && <Text>{t("loading")}</Text>}
      {read === "done" && orders.length === 0 && <Text>{t("orders.none")}</Text>}
      {read !== "loading" && read !== "done" && (
        <Notice
          text={t(read)}
          action={{ label: t("moderation.retry"), onPress: () => void readAfter(orders, next) }}
        />
      )}
      {read === "done" && next !== null && (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton label={t("log.more")} onPress={() => void readAfter(orders, next)} />
        </View>
      )}
    </>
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
