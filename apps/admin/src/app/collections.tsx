// The Collections section: the collections in Explore, also ended ones, and
// the form that opens or changes one. What a curator makes lives in the
// screen's state and goes with it.

import type { StaffClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useCallback, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { CollectionForm } from "../collections/CollectionForm";
import { type Draft, draftOf, type KeptCollection, newDraft } from "../collections/draft";
import { useDevice } from "../device/DeviceProvider";
import type { Hub } from "../device/hub";
import { useText } from "../i18n";
import { Quoted } from "../moderation/content";
import { sentWith } from "../moderation/decision";
import { SendControls, useSending } from "../moderation/form";
import { plain, when } from "../moderation/words";
import { Heading } from "../screens/Heading";
import { type Refusal, readsMeAgain, refusalOf } from "../staff/refusal";
import { sectionsFor } from "../staff/sections";

export default function Collections() {
  const t = useText();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  const { permissions } = step.me;
  const allowed = sectionsFor(permissions).some((section) => section.href === "/collections");
  return (
    <>
      <Heading key={String(allowed)}>{t("collections.title")}</Heading>
      {allowed ? (
        <Desk client={step.client} hub={step.hub} />
      ) : (
        <Text>{t("collections.not_in_role")}</Text>
      )}
    </>
  );
}

type Told = "collections.saved" | "collections.closed";

function Desk({ client, hub }: { client: StaffClient; hub: Hub }) {
  const t = useText();
  const theme = useTheme();
  const { announce, readMe } = useDevice();
  const [kept, setKept] = useState<readonly KeptCollection[] | null>(null);
  const [refusal, setRefusal] = useState<Refusal | null>(null);
  const [form, setForm] = useState<Draft | null>(null);
  const [told, setTold] = useState<{ readonly text: Told } | null>(null);
  /** Whether the form is open, also for an answer that an earlier render waits for. */
  const writing = useRef(false);
  const abort = useRef(new AbortController());
  const top = useRef<ComponentRef<typeof View>>(null);
  const read = useCallback(async () => {
    // The answer of an overtaken read is dropped.
    abort.current.abort();
    abort.current = new AbortController();
    const { signal } = abort.current;
    const answer = await client.collections(signal);
    if (signal.aborted) return;
    if (answer.ok) setKept(answer.data.collections);
    const why = answer.ok ? null : refusalOf(answer.error);
    setRefusal(why);
    if (why !== null && readsMeAgain(why)) void readMe();
  }, [client, readMe]);
  useEffect(() => {
    void read();
    return () => abort.current.abort();
  }, [read]);
  const tell = (text: Told) => {
    setTold({ text });
    announce(text);
    void read();
  };
  const close = () => {
    writing.current = false;
    setForm(null);
    setTold(null);
    webElement(top.current)?.focus();
  };
  const onEnded = () => {
    tell("collections.closed");
    // A form opened while the collection ended is about another one: it stays,
    // and so does the focus in it.
    if (!writing.current) webElement(top.current)?.focus();
  };
  const start = (draft: Draft) => {
    writing.current = true;
    setTold(null);
    setForm(draft);
  };
  const changed = kept?.find(({ id }) => id === form?.id);
  const hidden = changed?.posts.filter(({ shown }) => !shown).map(({ post_id }) => post_id);

  return (
    <>
      <View ref={top} tabIndex={-1}>
        <Panel>
          {told !== null && <Text testID="collections-told">{t(told.text)}</Text>}
          <Text>{t("collections.intro")}</Text>
          <Text>{t("collections.guide")}</Text>
        </Panel>
      </View>
      {form === null ? (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            variant="primary"
            label={t("collections.new")}
            onPress={() => start(newDraft())}
          />
        </View>
      ) : (
        <CollectionForm
          client={client}
          hub={hub}
          first={form}
          hidden={new Set(hidden)}
          onDone={() => {
            close();
            tell("collections.saved");
          }}
          onRefused={() => void read()}
          onLeave={close}
        />
      )}
      {refusal !== null && (
        <Notice
          text={t(refusal)}
          action={{ label: t("moderation.retry"), onPress: () => void read() }}
        />
      )}
      {kept === null && refusal === null && <Text>{t("loading")}</Text>}
      {kept?.length === 0 && <Text>{t("collections.none")}</Text>}
      {kept !== null && kept.length > 0 && (
        <View role="list" testID="collections" style={{ gap: theme.space.lg }}>
          {kept.map((collection) => (
            <View key={collection.id} role="listitem">
              <Kept
                client={client}
                kept={collection}
                locked={form !== null}
                onChange={() => start(draftOf(collection))}
                onEnded={onEnded}
              />
            </View>
          ))}
        </View>
      )}
    </>
  );
}

function Kept({
  client,
  kept,
  locked,
  onChange,
  onEnded,
}: {
  client: StaffClient;
  kept: KeptCollection;
  /** Whether the form is open. */
  locked: boolean;
  onChange: () => void;
  onEnded: () => void;
}) {
  const t = useText();
  const intl = useIntl();
  const theme = useTheme();
  const [open, setOpen] = useState(false);
  const { title, sentence, posts, ended } = kept;
  const name = plain(title.en);
  const ending = useSending(
    (id: string, signal) => client.endCollection(id, signal),
    (error) => sentWith(error, () => null),
    { done: onEnded, first: () => undefined, field: () => undefined },
  );
  const named = (label: string) => `${label}: ${name}`;
  return (
    <Panel gap="md">
      <Text variant="title" level={2}>
        {name}
      </Text>
      <Text>{plain(sentence.en)}</Text>
      <Quoted label={t("collections.in_german")} text={`${title.de}\n${sentence.de}`} />
      <Text>
        {t("collections.runs", {
          ended: `${ended}`,
          start: when(intl, kept.started_at),
          end: when(intl, kept.ends_at),
        })}
      </Text>
      {!ended && (
        <Text>
          {t("collections.found", {
            shown: posts.filter(({ shown }) => shown).length,
            count: posts.length,
          })}
        </Text>
      )}
      <Text variant="caption" tone="muted">
        {t("collections.changed_by", { staff: kept.changed_by })}
      </Text>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton
          label={t(open ? "collections.hide_posts" : "collections.show_posts")}
          name={named(t(open ? "collections.hide_posts" : "collections.show_posts"))}
          onPress={() => setOpen(!open)}
        />
        {!ended && (
          <PillButton
            label={t("collections.change")}
            name={named(t("collections.change"))}
            onPress={onChange}
            disabled={locked || ending.stage.kind !== "editing"}
          />
        )}
      </View>
      {open && (
        <View role="list" style={{ gap: theme.space.xs }}>
          {posts.map(({ post_id, shown }) => (
            <View key={post_id} role="listitem">
              <Text selectable>{t("collections.post", { id: post_id })}</Text>
              {!shown && <Text tone="muted">{t("collections.post_hidden")}</Text>}
            </View>
          ))}
        </View>
      )}
      {!ended && !locked && (
        <SendControls
          sending={ending}
          question={() => t("collections.question_end", { title: name })}
          words={{
            submit: "collections.end",
            cancel: "collections.keep",
            confirm: "collections.end_confirm",
            sending: "collections.ending",
            lost: "collections.end_lost",
          }}
          values={{}}
          name={named}
          onSubmit={() => ending.ask(kept.id)}
        />
      )}
    </Panel>
  );
}
