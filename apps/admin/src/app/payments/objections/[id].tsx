import { loadCrypto, type StaffClient } from "@whitespace/crypto";
import { Notice, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { router, useLocalSearchParams } from "expo-router";
import { type ComponentRef, useEffect, useMemo, useRef, useState } from "react";
import { View } from "react-native";
import { useDevice } from "../../../device/DeviceProvider";
import type { Hub } from "../../../device/hub";
import { useText } from "../../../i18n";
import { ReportedPost, usePostUnder } from "../../../moderation/content";
import { useImageFrames } from "../../../moderation/PostImages";
import { ObjectionContent } from "../../../objections/content";
import { DecideForm } from "../../../objections/DecideForm";
import { type Agreed, agreedIn, livePostOf, type ObjectionCase } from "../../../objections/words";
import { useCases } from "../../../payments/cases";
import { Heading } from "../../../screens/Heading";
import { type Refusal, readsMeAgain, refusalOf } from "../../../staff/refusal";

export default function Objection() {
  const { id = "" } = useLocalSearchParams<{ id: string }>();
  const { step } = useDevice();
  if (step.kind !== "signed_in") return null;
  return <ObjectionScreen key={id} id={id} client={step.client} hub={step.hub} />;
}

/** One objection to a paid part or month: everything to decide by, and the decision. Each read is in the staff log. */
function ObjectionScreen({ id, client, hub }: { id: string; client: StaffClient; hub: Hub }) {
  const t = useText();
  const theme = useTheme();
  const { announce, readMe } = useDevice();
  const { reload, left } = useCases();
  const [shown, setShown] = useState<{ view: ObjectionCase; agreed: Agreed | null } | null>(null);
  // Why the newest read failed. What was read before it stays, with the form.
  const [refusal, setRefusal] = useState<Refusal | "objections.not_found" | null>(null);
  // A new object reads again. `asked` by the button, which announces the answer.
  const [request, setRequest] = useState({ asked: false, count: 0 });
  const [told, setTold] = useState<"objections.done" | "objections.first" | null>(null);
  const note = useRef<ComponentRef<typeof View>>(null);
  const again = (asked: boolean) => setRequest(({ count }) => ({ asked, count: count + 1 }));
  useEffect(() => {
    left.current = id;
  }, [left, id]);
  useEffect(() => {
    const own = new AbortController();
    void client.objection(id, own.signal).then(async (answer) => {
      if (own.signal.aborted) return;
      if (answer.ok) {
        const agreed = agreedIn(await loadCrypto(), answer.data);
        if (own.signal.aborted) return;
        setShown({ view: answer.data, agreed });
        setRefusal(null);
        if (request.asked) announce("objections.one_read");
        return;
      }
      const { error } = answer;
      const missing = error.kind === "problem" && error.is("objection_not_found");
      const why = missing ? "objections.not_found" : refusalOf(error);
      setRefusal(why);
      if (readsMeAgain(why)) void readMe();
    });
    return () => own.abort();
  }, [client, id, request, announce, readMe]);
  useEffect(() => {
    if (told !== null) webElement(note.current)?.focus();
  }, [told]);
  const livePost = shown && livePostOf(shown.view, shown.agreed);
  const of = shown === null ? "none" : shown.view.month == null ? "part" : "month";
  const end = (text: "objections.done" | "objections.first") => {
    setTold(text);
    again(false);
    void reload();
  };
  return (
    <>
      <Heading>{t("objections.one_title", { of })}</Heading>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        <PillButton
          role="link"
          href="/payments"
          onPress={() => router.navigate("/payments")}
          label={t("payments.back")}
        />
        <PillButton
          label={t("objections.read_one")}
          onPress={() => {
            setTold(null);
            again(true);
          }}
        />
      </View>
      {told !== null && (
        <View ref={note} tabIndex={-1} testID="objection-note">
          <Text>{t(told)}</Text>
        </View>
      )}
      {shown === null && refusal === null && <Text>{t("loading")}</Text>}
      {refusal !== null && <Notice text={t(refusal)} />}
      {shown !== null && (
        <>
          <ObjectionContent id={id} {...shown} livePost={livePost} />
          {livePost !== null && (
            <LivePost key={request.count} id={livePost} client={client} hub={hub} />
          )}
          {/* What was decided here stands, also while the page reads it. */}
          {of !== "none" && shown.view.can_decide && told === null && (
            <DecideForm
              client={client}
              id={id}
              of={of}
              onDone={() => end("objections.done")}
              onFirst={() => end("objections.first")}
            />
          )}
        </>
      )}
    </>
  );
}

/** The post of the part as everybody reads it, with its pictures, each covered until somebody asks for it. */
function LivePost({ id, client, hub }: { id: string; client: StaffClient; hub: Hub }) {
  const t = useText();
  const { shown, open } = usePostUnder(client, hub, id);
  const delisted = useMemo(
    () => new Set(shown?.kind === "verified" ? shown.delisted : []),
    [shown],
  );
  const frames = useImageFrames(open, delisted);
  return (
    <>
      <ReportedPost
        post={shown}
        state={null}
        frames={frames}
        heading="objections.live_post"
        author={shown?.kind === "verified" ? shown.post.accountText : null}
      />
      {shown?.kind === "verified" && <Text>{t("objections.look")}</Text>}
    </>
  );
}
