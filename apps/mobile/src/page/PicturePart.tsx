import type { MessageId } from "@whitespace/i18n";
import { Notice, PillButton, Text, useTheme } from "@whitespace/ui";
import { useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { ProblemNotice } from "../components/ProblemNotice";
import { refusalText } from "../compose/ComposeScreen";
import { PICTURE_MAX_BYTES, PICTURE_SIDES } from "../photos/plan";
import type { PhotoPrep, PickedPhoto } from "../photos/prepare";
import type { AccountApi, Outcome, PhotoKit } from "../session/controller";
import type { Problem } from "../session/problems";
import { storesFor } from "../state/accountStores";
import type { PagePicture } from "../state/pictures";
import { PageAvatar } from "./PageAvatar";

/** The square copy of `source` the hub takes: a busy one is over its bytes at the full size and is written smaller. */
async function copyOf(kit: PhotoKit, { blob }: PickedPhoto): Promise<PhotoPrep> {
  const [full, small] = PICTURE_SIDES;
  const prep = await kit.prepare(blob, 1, full);
  if (!prep.ok || prep.photo.size <= PICTURE_MAX_BYTES) return prep;
  prep.photo.release();
  return kit.prepare(blob, 1, small);
}

/**
 * Where a person sets and removes the picture of a page: their own, or that
 * of an organisation or project they own or administer. Each press sends at
 * once, so it needs no saving with the rest of the page.
 */
export function PicturePart({
  api,
  page,
  name,
  picture,
  removed = false,
  onChanged,
}: {
  api: AccountApi;
  page: string;
  /** The name of the page, for the initials. */
  name: string;
  picture?: PagePicture;
  /** Whether a moderation decision removed the last one. */
  removed?: boolean;
  /** Takes the content id of the new picture, or null once the page has none. */
  onChanged: (picture: string | null) => void;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const { announcer } = storesFor(api);
  const [busy, setBusy] = useState(false);
  const [refused, setRefused] = useState<string | null>(null);
  const [problem, setProblem] = useState<Problem | null>(null);
  const choose = useRef<FocusTarget>(null);
  const kit = api.photos;

  /** Runs `send`, whose null says that nothing was sent. The buttons stay on: one that turns off loses focus on the web. */
  const run = async (send: () => Promise<Outcome<string | null> | null>, said: MessageId) => {
    if (busy) return;
    setBusy(true);
    setRefused(null);
    setProblem(null);
    let answer: Outcome<string | null> | null;
    try {
      answer = await send();
    } catch {
      // A file can go away between the choice and the read.
      answer = { ok: false, problem: { kind: "unexpected" } };
    } finally {
      setBusy(false);
    }
    if (answer === null) return;
    if (!answer.ok) {
      setProblem(answer.problem);
      return;
    }
    onChanged(answer.value);
    announcer.say(said);
    // The button that removes leaves with the picture.
    if (answer.value === null) focus(choose.current);
  };
  const pick = (photos: PhotoKit) =>
    run(async () => {
      const [file] = await photos.pick(false);
      if (file === undefined) return null;
      const prep = await copyOf(photos, file);
      file.blob.release?.();
      if (!prep.ok) {
        setRefused(refusalText(intl, { name: file.name, refusal: prep.refusal }));
        return null;
      }
      const answer = await api.setPicture(page, prep.photo);
      prep.photo.release();
      return answer;
    }, "picture.saved");

  return (
    <View style={{ gap: theme.space.md }} testID="picture">
      <Text variant="label">{intl.formatMessage({ id: "picture.title" })}</Text>
      <PageAvatar name={name} picture={picture} size="page" />
      <Text tone="muted">
        {intl.formatMessage({ id: removed ? "picture.removed" : "picture.hint" })}
      </Text>
      <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
        {kit !== undefined && (
          <PillButton
            ref={choose}
            label={intl.formatMessage({
              id: busy
                ? "picture.busy"
                : picture === undefined
                  ? "picture.choose"
                  : "picture.change",
            })}
            onPress={() => void pick(kit)}
          />
        )}
        {picture !== undefined && (
          <PillButton
            label={intl.formatMessage({ id: "picture.remove" })}
            onPress={() => void run(() => api.removePicture(page), "picture.gone")}
          />
        )}
      </View>
      {refused !== null && <Notice text={refused} />}
      {problem !== null && <ProblemNotice problem={problem} />}
    </View>
  );
}
