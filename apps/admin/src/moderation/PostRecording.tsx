// A video or a sound of a reported post, covered until the moderator shows
// it, and then in the player of the app people post with, where a video starts
// without sound and buttons help to look closer. Nothing plays by itself.

import { type CasePostRead, type PostBlock, pictureOf, readPlayback } from "@whitespace/crypto";
import {
  attach,
  type LoadObject,
  type RecordingRead,
  recordingRead,
} from "@whitespace/crypto/feed";
import { PHOTO_MAX_HEIGHT, Photo, PillButton, Text, useTheme } from "@whitespace/ui";
import { Player } from "@whitespace/ui/player";
import { useEffect, useState } from "react";
import { View } from "react-native";
import { useText } from "../i18n";
import type { Frame } from "./images";
import { AltText, FAILURES, type Open } from "./PostImages";
import { plain } from "./words";

export type PostRecordingProps = {
  block: PostBlock;
  /** Its place among the videos and recordings of the post, from 1, and how many there are. */
  position: number;
  count: number;
  /** What the read of the post gave to show and play it with. */
  content: {
    readonly recordings: CasePostRead["recordings"];
    readonly open: Open | null;
    readonly load: LoadObject | null;
  };
  /** The originals the hub delisted. */
  delisted: ReadonlySet<string>;
  /** Runs once it plays. */
  onPlays: () => void;
};

/**
 * One video or sound. "Show" fetches its picture alone, and the player
 * fetches what plays once the moderator presses play. "Cover", a delisting
 * and leaving the case take both off the page.
 */
export function PostRecording({
  block,
  position,
  count,
  content: { recordings, open, load },
  delisted: gone,
  onPlays,
}: PostRecordingProps) {
  const t = useText();
  const theme = useTheme();
  const [pressed, setPressed] = useState(false);
  const [frame, setFrame] = useState<Frame | null>(null);
  const objects = recordings.get(block.recordingOriginal ?? "") ?? "unreachable";
  // Without its picture it still plays, but not without another of its parts.
  const delisted = objects === "removed" || gone.has(block.recordingOriginal ?? "");
  const pictureDelisted = gone.has(block.imageOriginal ?? "");
  const shown = pressed && !delisted;
  const video = block.kind === "video";
  const at = { medium: video ? "video" : "sound", position, count };
  useEffect(() => {
    const picture = pictureOf(block);
    if (!shown || pictureDelisted || picture === null || open === null) return;
    const stop = new AbortController();
    let release = () => {};
    void open(picture, stop.signal).then((next) => {
      if (next?.kind === "shown") release = next.image.release;
      if (stop.signal.aborted) release();
      else setFrame(next);
    });
    return () => {
      stop.abort();
      release();
      setFrame(null);
    };
  }, [shown, pictureDelisted, block, open]);
  const read = async (signal: AbortSignal): Promise<RecordingRead> => {
    if (load === null || typeof objects === "string") {
      return { kind: "failed", failure: typeof objects === "string" ? objects : "unreachable" };
    }
    return recordingRead(await readPlayback(objects, (object) => load(object, signal)), load);
  };
  const picture = (start?: () => void) => (
    <Photo
      ratio={(block.width ?? 1) / (block.height ?? 1)}
      maxHeight={PHOTO_MAX_HEIGHT}
      label={t(shown ? "case.recording_picture" : "case.recording_picture_covered", at)}
      {...(frame?.kind === "shown" && { uri: frame.image.uri })}
      {...(start !== undefined && { press: { label: "", icon: "play", onPress: start } })}
    />
  );
  const pictureStatus = () => {
    if (pictureDelisted && !delisted) return t(FAILURES.delisted);
    if (!shown || frame?.kind === "shown") return null;
    return frame?.kind === "failed"
      ? t(FAILURES[frame.failure])
      : t("case.recording_picture_loading", at);
  };
  const pictured = video || block.imageOriginal !== null;
  return (
    <View style={{ gap: theme.space.xs }} testID={`recording-${position}`}>
      <Text variant="caption" tone="muted">
        {t("case.recording", at)}
      </Text>
      {block.title !== null && (
        <Text>{t("case.recording_title", { title: plain(block.title) })}</Text>
      )}
      {!shown && pictured && picture()}
      {!shown && (
        <Text>{t(delisted ? "case.recording_delisted" : "case.recording_covered", at)}</Text>
      )}
      {shown && (
        <Player
          video={video}
          name={t("case.recording", at)}
          ratio={(block.width ?? 1) / (block.height ?? 1)}
          maxHeight={PHOTO_MAX_HEIGHT}
          seconds={(block.durationMs ?? 0) / 1000}
          near
          // Sound alone plays to be heard.
          muted={video}
          picture={pictured ? picture : null}
          attach={(element, ...hears) => {
            element.addEventListener("playing", onPlays, { once: true });
            const detach = attach(element, read, ...hears);
            return () => {
              element.removeEventListener("playing", onPlays);
              detach();
            };
          }}
          words={{
            start: t("player.start"),
            pause: t("player.pause"),
            position: t("player.position"),
            loading: t("player.loading"),
            soundOn: t("player.sound_on"),
            soundOff: t("player.sound_off"),
            fullScreen: t("player.full_screen"),
            fullScreenExit: t("player.full_screen_exit"),
            retry: t("case.image_retry"),
            length: (length) => t("player.length", { ...at, length }),
            at: (now, length) => t("player.at", { at: now, length }),
            failed: (reason) => t("player.failed", { ...at, reason }),
            closer: {
              back: t("player.back"),
              forward: t("player.forward"),
              slow: t("player.slow"),
              normal: t("player.normal"),
            },
          }}
        />
      )}
      {block.imageOriginal !== null && <Text aria-live="polite">{pictureStatus()}</Text>}
      {pictured && <AltText text={block.altText} />}
      {!delisted && (
        <View style={{ flexDirection: "row" }}>
          <PillButton
            label={t(shown ? "case.recording_cover" : "case.recording_show", at)}
            onPress={() => setPressed(!shown)}
          />
        </View>
      )}
    </View>
  );
}
