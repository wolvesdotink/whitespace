// A post as a curator reads it before they choose it: opened by its address
// in the app, or from the collection, and verified as its author's. The page
// shows its texts and descriptions and fetches no picture: the curator looks
// at those in the app, as any reader does.

import type { CandidateRead, StaffClient } from "@whitespace/crypto";
import { Notice, Panel, PillButton, Text, TextField, useTheme, webElement } from "@whitespace/ui";
import { type ComponentRef, useEffect, useRef, useState } from "react";
import { View } from "react-native";
import { useDevice } from "../device/DeviceProvider";
import type { Hub } from "../device/hub";
import { useText } from "../i18n";
import { CameBack, Quoted, readContent } from "../moderation/content";
import { namedBy } from "../moderation/order";
import { postNotice } from "../moderation/words";
import { readsMeAgain } from "../staff/refusal";
import { firstWords } from "./draft";

const focusedOn = (view: ComponentRef<typeof View> | null) =>
  webElement(view)?.ownerDocument.activeElement ?? null;

export function Candidate({
  staff,
  hub,
  asked,
  onAsk,
  chosen,
  onRead,
  onAdd,
  locked,
}: {
  staff: StaffClient;
  hub: Hub;
  /** The post to read. A new object reads it again. */
  asked: { readonly id: string } | null;
  onAsk: (id: string) => void;
  /** The posts of the collection, which cannot go in twice. */
  chosen: readonly string[];
  /** The first words of a post that verified. */
  onRead: (id: string, words: string | null) => void;
  onAdd: (id: string) => void;
  /** Whether the collection must not change now. */
  locked: boolean;
}) {
  const t = useText();
  const theme = useTheme();
  const { readMe } = useDevice();
  const [link, setLink] = useState("");
  const [wrong, setWrong] = useState(false);
  const [shown, setShown] = useState<CandidateRead | null>(null);
  const box = useRef<ComponentRef<typeof View>>(null);
  // What held the focus when the read began: the button that asked for it.
  const pressed = useRef<Element | null>(null);
  // biome-ignore lint/correctness/useExhaustiveDependencies: `asked` alone starts a read
  useEffect(() => {
    if (asked === null) return;
    pressed.current = focusedOn(box.current);
    setShown(null);
    return readContent(
      hub,
      ({ client: directory, viewer, signal }) =>
        staff.candidate({ postId: asked.id, viewer, directory, signal }),
      (answer) => {
        setShown(answer);
        const { read } = answer;
        if (read.kind === "verified") onRead(asked.id, firstWords(read.post.blocks));
        const notice = postNotice(read, null);
        if (notice !== null && readsMeAgain(notice)) void readMe();
      },
    );
  }, [staff, hub, asked]);
  useEffect(() => {
    // Not away from what the curator turned to while the post was read.
    if (shown === null || focusedOn(box.current) !== pressed.current) return;
    webElement(box.current)?.focus();
  }, [shown]);

  const ask = () => {
    const named = namedBy(link.trim());
    const id = named !== null && "post_id" in named ? named.post_id : null;
    setWrong(id == null);
    if (id != null) onAsk(id);
  };

  return (
    <View style={{ gap: theme.space.md }}>
      <TextField
        testID="collection-link"
        label={t("collections.link")}
        hint={t("collections.link_hint")}
        value={link}
        onChangeText={(text) => {
          setLink(text);
          setWrong(false);
        }}
        autoCapitalize="none"
        autoCorrect={false}
        onSubmitEditing={ask}
        {...(wrong && { error: t("collections.error.link") })}
      />
      <View style={{ alignItems: "flex-start" }}>
        <PillButton label={t("collections.read_post")} onPress={ask} />
      </View>
      {asked !== null && (
        <View ref={box} tabIndex={-1} testID="collection-candidate">
          <Panel>
            {shown === null ? (
              <Text>{t("loading")}</Text>
            ) : (
              <Post
                shown={shown}
                inside={chosen.includes(asked.id)}
                locked={locked}
                onAdd={() => {
                  onAdd(asked.id);
                  setLink("");
                }}
              />
            )}
          </Panel>
        </View>
      )}
    </View>
  );
}

function Post({
  shown: { read, topic, unfit },
  inside,
  locked,
  onAdd,
}: {
  shown: CandidateRead;
  inside: boolean;
  locked: boolean;
  onAdd: () => void;
}) {
  const t = useText();
  const theme = useTheme();
  if (read.kind === "not_found") return <Notice text={t("collections.post_not_found")} />;
  if (read.kind !== "verified") return <Notice text={t(postNotice(read, null) ?? "loading")} />;
  const { blocks, accountText } = read.post;
  return (
    <View style={{ gap: theme.space.md }}>
      <Text>{t("case.author", { author: accountText })}</Text>
      <CameBack content={read.post} />
      {topic !== undefined && <Text>{t("case.topic", { topic })}</Text>}
      {blocks.map(({ kind, text, altText }, index) => (
        <Quoted
          // biome-ignore lint/suspicious/noArrayIndexKey: the blocks of a verified post never change order.
          key={index}
          label={t("collections.part", { kind })}
          text={
            kind === "unsupported"
              ? t("collections.part_unknown")
              : (text ?? altText ?? t("case.image_no_alt"))
          }
        />
      ))}
      <Text>{t("collections.look")}</Text>
      {unfit !== undefined && <Notice text={t("collections.unfit", { why: unfit })} />}
      {inside && <Text>{t("collections.inside")}</Text>}
      {unfit === undefined && !inside && (
        <View style={{ alignItems: "flex-start" }}>
          <PillButton label={t("collections.add")} onPress={onAdd} disabled={locked} />
        </View>
      )}
    </View>
  );
}
