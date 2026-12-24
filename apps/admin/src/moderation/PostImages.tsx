// The images of a reported post or story, each covered until the moderator shows it
// by its own press. This screen's hook is the one owner of the frames and
// of the object addresses of shown images: it revokes an address when its
// image is covered again, delisted, or the case is left.

import type { VerifiedImage } from "@whitespace/crypto";
import { ratioOf } from "@whitespace/crypto/image-ratio";
import type { AdminMessageId } from "@whitespace/i18n/admin";
import { PHOTO_MAX_HEIGHT, Photo, PillButton, Text, useTheme } from "@whitespace/ui";
import { type ReactNode, useCallback, useEffect, useRef, useState } from "react";
import { View } from "react-native";
import { useText } from "../i18n";
import { canRetry, type Frame, type ImageFailure, type OpenedImage } from "./images";
import { plain } from "./words";

const COVERED: Frame = Object.freeze({ kind: "covered" });
const LOADING: Frame = Object.freeze({ kind: "loading" });

export const FAILURES: Record<ImageFailure, AdminMessageId> = {
  unreachable: "case.image_unreachable",
  altered: "case.image_altered",
  too_large: "case.image_too_large",
  missing: "case.image_missing",
  unlisted: "case.image_unlisted",
  elsewhere: "case.image_elsewhere",
  unshowable: "case.image_unshowable",
  no_preview: "case.image_no_preview",
  no_picture: "case.image_no_picture",
  delisted: "case.image_delisted",
};

/** Opens one image: the frame it ends in, or `null` once `signal` stopped it. */
export type Open = (image: OpenedImage, signal: AbortSignal) => Promise<Frame | null>;

export type ImageFrames = {
  readonly frameOf: (image: VerifiedImage) => Frame;
  /** How many images showed clearly in this visit of the case, covered again or not. */
  readonly seen: number;
  readonly show: (image: VerifiedImage) => void;
  readonly cover: (image: VerifiedImage) => void;
  /** Shows a known picture as it is, once `show` showed it grey and blurred. */
  readonly clear: (image: VerifiedImage) => void;
};

/** A picture that a list of known pictures knows, in grey and too blurred to make out, while `on`. */
export function Blurred({ on, children }: { on: boolean; children: ReactNode }) {
  return (
    <View style={{ overflow: "hidden" }}>
      <View style={on && { filter: "grayscale(1) blur(32px)" }}>{children}</View>
    </View>
  );
}

/**
 * The frames of a post's images, keyed by block. An image of `delisted` is
 * never fetched, and one shown is covered once the hub delists it.
 */
export function useImageFrames(open: Open | null, delisted: ReadonlySet<string>): ImageFrames {
  const [frames, setFrames] = useState<ReadonlyMap<number, Frame>>(() => new Map());
  const [seen, setSeen] = useState<ReadonlySet<number>>(() => new Set());
  const running = useRef(new Map<number, AbortController>());
  // The release of each shown image, by block, with its original.
  const releases = useRef(new Map<number, { original: string; release: () => void }>());
  const delistedNow = useRef(delisted);
  delistedNow.current = delisted;
  const set = (block: number, frame: Frame) => setFrames((now) => new Map(now).set(block, frame));
  const cover = useCallback((image: VerifiedImage) => {
    running.current.get(image.block)?.abort();
    running.current.delete(image.block);
    releases.current.get(image.block)?.release();
    releases.current.delete(image.block);
    setFrames((now) => new Map(now).set(image.block, COVERED));
  }, []);
  useEffect(
    () => () => {
      for (const stop of running.current.values()) stop.abort();
      for (const { release } of releases.current.values()) release();
      running.current.clear();
      releases.current.clear();
    },
    [],
  );
  // A viewer shows no delisted object, even a verified copy it holds
  // (storage protocol section 16).
  useEffect(() => {
    for (const [block, { original, release }] of releases.current) {
      if (!delisted.has(original)) continue;
      release();
      releases.current.delete(block);
    }
  }, [delisted]);
  const show = (image: VerifiedImage) => {
    if (open === null || delisted.has(image.original)) return;
    const stop = new AbortController();
    running.current.set(image.block, stop);
    set(image.block, LOADING);
    void open(image, stop.signal).then((frame) => {
      if (running.current.get(image.block) !== stop) {
        if (frame?.kind === "shown") frame.image.release();
        return;
      }
      running.current.delete(image.block);
      if (frame === null) return;
      if (frame.kind === "shown" && delistedNow.current.has(image.original)) {
        frame.image.release();
        return;
      }
      if (frame.kind === "shown") {
        releases.current.set(image.block, {
          original: image.original,
          release: frame.image.release,
        });
        if (!frame.known) setSeen((now) => new Set(now).add(image.block));
      }
      set(image.block, frame);
    });
  };
  const clear = (image: VerifiedImage) => {
    const frame = frames.get(image.block);
    if (frame?.kind !== "shown") return;
    const { known: _, ...shown } = frame;
    set(image.block, shown);
    setSeen((now) => new Set(now).add(image.block));
  };
  const frameOf = (image: VerifiedImage): Frame =>
    delisted.has(image.original)
      ? { kind: "failed", failure: "delisted" }
      : (frames.get(image.block) ?? COVERED);
  return { frameOf, seen: seen.size, show, cover, clear };
}

/**
 * Each image of the post in its order, in the frame its author signed. The
 * picture of a page is not `described`: nobody can write a text for it.
 */
export function PostImages({
  images,
  frames,
  described = true,
}: {
  images: readonly VerifiedImage[];
  frames: ImageFrames;
  described?: boolean;
}) {
  const theme = useTheme();
  return (
    <View style={{ gap: theme.space.lg }}>
      {images.map((image, index) => (
        <ImageFrame
          key={image.block}
          image={image}
          position={index + 1}
          count={images.length}
          frame={frames.frameOf(image)}
          frames={frames}
          described={described}
        />
      ))}
    </View>
  );
}

function ImageFrame({
  image,
  position,
  count,
  frame,
  frames,
  described,
}: {
  image: VerifiedImage;
  position: number;
  count: number;
  frame: Frame;
  frames: ImageFrames;
  described: boolean;
}) {
  const t = useText();
  const theme = useTheme();
  const at = { position, count };
  const alt = altOf(image.altText);
  const shown = frame.kind === "shown" ? frame.image : null;
  const known = frame.kind === "shown" && frame.known === true;
  const label =
    shown === null
      ? t("case.image_label_covered", at)
      : alt === null
        ? t("case.image_label_no_alt", at)
        : t("case.image_label_alt", { ...at, alt });
  const status =
    frame.kind === "covered"
      ? t("case.image_covered")
      : frame.kind === "loading"
        ? t("case.image_loading", at)
        : frame.kind === "failed"
          ? t(FAILURES[frame.failure])
          : known
            ? t("case.image_known")
            : frame.preview
              ? t("case.image_preview")
              : null;
  const delisted = frame.kind === "failed" && frame.failure === "delisted";
  return (
    <View style={{ gap: theme.space.xs }} testID={`image-${position}`}>
      <Text variant="caption" tone="muted">
        {t("case.image", at)}
      </Text>
      <Blurred on={known}>
        <Photo
          ratio={ratioOf(image.aspectRatio)}
          maxHeight={PHOTO_MAX_HEIGHT}
          label={label}
          {...(shown !== null && {
            uri: shown.uri,
            size: { width: shown.width, height: shown.height },
          })}
          testID={`image-${position}-frame`}
        />
      </Blurred>
      <Text aria-live="polite">{status}</Text>
      {described && <AltText text={image.altText} />}
      {!delisted && (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          <PillButton
            label={t(frame.kind === "covered" ? "case.image_show" : "case.image_cover", at)}
            onPress={() => (frame.kind === "covered" ? frames.show(image) : frames.cover(image))}
          />
          {known && (
            <PillButton label={t("case.image_clear", at)} onPress={() => frames.clear(image)} />
          )}
          {frame.kind === "failed" && canRetry(frame.failure) && (
            <PillButton label={t("case.image_retry")} onPress={() => frames.show(image)} />
          )}
        </View>
      )}
    </View>
  );
}

function altOf(text: string | null): string | null {
  return text === null || text === "" ? null : plain(text);
}

/** The author's alt text beside an image, or that they gave none. */
export function AltText({ text }: { text: string | null }) {
  const t = useText();
  const alt = altOf(text);
  if (alt === null) return <Text>{t("case.image_no_alt")}</Text>;
  return (
    <View>
      <Text variant="caption" tone="muted">
        {t("case.image_alt")}
      </Text>
      <Text>{alt}</Text>
    </View>
  );
}
