// The form of one collection: its words in both languages, its end and its
// posts in order. It lives in the form's state alone until the curator
// confirms it, and then goes to the hub as a whole.

import type { StaffClient } from "@whitespace/crypto";
import { Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { type TextInput, View } from "react-native";
import type { Hub } from "../device/hub";
import { useText } from "../i18n";
import { SendControls, useSending } from "../moderation/form";
import { Candidate } from "./Candidate";
import {
  bodyOf,
  type Draft,
  type Errors,
  type Field,
  moved,
  type NewCollection,
  questionOf,
  sentOf,
  TEXTS,
} from "./draft";

/** The parts of the form in their order. */
const FIELDS: readonly Field[] = [...TEXTS, "end", "posts"];

export function CollectionForm({
  client,
  hub,
  first,
  hidden,
  onDone,
  onRefused,
  onLeave,
}: {
  client: StaffClient;
  hub: Hub;
  /** What the form starts from. */
  first: Draft;
  /** The posts of the collection that readers do not find now. */
  hidden: ReadonlySet<string>;
  onDone: () => void;
  /** The hub says something else of the collection than the list shows. */
  onRefused: () => void;
  onLeave: () => void;
}) {
  const t = useText();
  const theme = useTheme();
  const [draft, setDraft] = useState(first);
  const [errors, setErrors] = useState<Errors>({});
  const [asked, setAsked] = useState<{ readonly id: string } | null>(null);
  const [words, setWords] = useState<ReadonlyMap<string, string | null>>(new Map());
  const title = useRef<ComponentRef<typeof View>>(null);
  const list = useRef<ComponentRef<typeof View>>(null);
  const inputs = useRef<Partial<Record<Field, ComponentRef<typeof TextInput> | null>>>({});
  const sending = useSending(
    (body: NewCollection, signal) => client.putCollection(draft.id, body, signal),
    (error) => {
      const sent = sentOf(error);
      if (sent.kind === "refused" && sent.certain) onRefused();
      return sent;
    },
    { done: onDone, first: () => undefined, field: setErrors },
  );
  useEffect(() => webElement(title.current)?.focus(), []);
  // The first wrong part takes focus once its sentence stands there.
  useEffect(() => {
    const wrong = FIELDS.find((field) => errors[field] !== undefined);
    if (wrong === undefined) return;
    webElement(wrong === "posts" ? list.current : (inputs.current[wrong] ?? null))?.focus();
  }, [errors]);
  const locked = sending.stage.kind !== "editing";

  const change = (next: Partial<Draft>) => {
    setDraft({ ...draft, ...next });
    setErrors({});
    sending.clear();
  };
  // The button pressed can go with its row or turn off, so focus moves to the list.
  const setPosts = (posts: readonly string[]) => {
    change({ posts });
    webElement(list.current)?.focus();
  };
  const ask = () => {
    const made = bodyOf(draft);
    setErrors("errors" in made ? made.errors : {});
    if ("body" in made) sending.ask(made.body);
  };
  const errorAt = (field: Field) => {
    const error = errors[field];
    return error === undefined ? null : t(...error);
  };
  const errorProps = (field: Field) => {
    const error = errorAt(field);
    return error === null ? {} : { error };
  };
  const nameOf = (id: string) => {
    const known = words.get(id);
    return known == null ? t("collections.post", { id }) : `“${known}”`;
  };
  const postsError = errorAt("posts");

  return (
    <Panel>
      <View style={{ gap: theme.space.lg }}>
        <View ref={title} tabIndex={-1}>
          <Text variant="title" level={2}>
            {t(first.version === 0 ? "collections.new" : "collections.changing")}
          </Text>
        </View>
        {TEXTS.map((field) => (
          <TextField
            key={field}
            ref={(input) => {
              inputs.current[field] = input;
            }}
            testID={`collection-${field}`}
            label={t(`collections.field.${field}`)}
            hint={t(
              field.startsWith("title") ? "collections.title_hint" : "collections.sentence_hint",
            )}
            value={draft[field]}
            onChangeText={(text) => change({ [field]: text })}
            disabled={locked}
            {...errorProps(field)}
          />
        ))}
        <TextField
          ref={(input) => {
            inputs.current.end = input;
          }}
          testID="collection-end"
          label={t("collections.field.end")}
          hint={t("collections.end_hint")}
          value={draft.end}
          onChangeText={(end) => change({ end })}
          autoCorrect={false}
          disabled={locked}
          {...errorProps("end")}
        />
        <View ref={list} tabIndex={-1}>
          <Text variant="title" level={3}>
            {t("collections.posts", { count: draft.posts.length })}
          </Text>
        </View>
        <View role="list" testID="collection-posts" style={{ gap: theme.space.md }}>
          {draft.posts.map((id, place) => {
            const row = `${place + 1}. ${nameOf(id)}`;
            const button = (label: string, onPress: () => void, off = false) => (
              <PillButton
                label={label}
                name={`${label}: ${row}`}
                onPress={onPress}
                disabled={locked || off}
              />
            );
            return (
              <View key={id} role="listitem" style={{ gap: theme.space.xs }}>
                <Text>{row}</Text>
                {hidden.has(id) && <Text tone="muted">{t("collections.post_hidden")}</Text>}
                <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
                  {button(t("collections.read_post"), () => setAsked({ id }))}
                  {button(
                    t("collections.up"),
                    () => setPosts(moved(draft.posts, place, -1)),
                    place === 0,
                  )}
                  {button(
                    t("collections.down"),
                    () => setPosts(moved(draft.posts, place, 1)),
                    place === draft.posts.length - 1,
                  )}
                  {button(t("collections.take_out"), () =>
                    setPosts(draft.posts.filter((post) => post !== id)),
                  )}
                </View>
              </View>
            );
          })}
        </View>
        <Candidate
          staff={client}
          hub={hub}
          asked={asked}
          onAsk={(id) => setAsked({ id })}
          chosen={draft.posts}
          onRead={(id, text) => setWords((before) => new Map(before).set(id, text))}
          onAdd={(id) => setPosts([...draft.posts, id])}
          locked={locked}
        />
        {postsError !== null && <Text role="alert">{postsError}</Text>}
        <SendControls
          sending={sending}
          question={(body) => questionOf(t, body)}
          words={{
            submit: first.version === 0 ? "collections.open" : "collections.save",
            confirm: "collections.confirm",
            sending: "collections.sending",
            lost: "collections.lost",
          }}
          values={{}}
          onSubmit={ask}
        />
        <View style={{ alignItems: "flex-start" }}>
          <PillButton
            label={t("collections.leave")}
            onPress={onLeave}
            disabled={sending.stage.kind === "sending"}
          />
        </View>
      </View>
    </Panel>
  );
}
