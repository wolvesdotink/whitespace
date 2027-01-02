// The images of a reported post or story, or the photos of reported messages,
// each covered until the moderator shows it by its own press. This screen's
// hook is the one owner of the frames and of the object addresses of shown
// images: it revokes an address when its image is covered again, delisted, or
// the case is left.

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
  old_browser: "case.image_old_browser",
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

const keyOf = ({ block, original }: VerifiedImage) => `${block} ${original}`;

/**
 * The frames of a case's images, each by its place and its original: messages
 * can change places when they are read again. An image of `delisted` is
 * never fetched, and one shown is covered once the hub delists it.
 */
export function useImageFrames(open: Open | null, delisted: ReadonlySet<string>): ImageFrames {
  const [frames, setFrames] = useState<ReadonlyMap<string, Frame>>(() => new Map());
  const [seen, setSeen] = useState<ReadonlySet<string>>(() => new Set());
  const running = useRef(new Map<string, AbortController>());
  // The release of each shown image, by its key, with its original.
  const releases = useRef(new Map<string, { original: string; release: () => void }>());
  const delistedNow = useRef(delisted);
  delistedNow.current = delisted;
  const set = (key: string, frame: Frame) => setFrames((now) => new Map(now).set(key, frame));
  const cover = useCallback((image: VerifiedImage) => {
    const key = keyOf(image);
    running.current.get(key)?.abort();
    running.current.delete(key);
    releases.current.get(key)?.release();
    releases.current.delete(key);
    setFrames((now) => new Map(now).set(key, COVERED));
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
    for (const [key, { original, release }] of releases.current) {
      if (!delisted.has(original)) continue;
      release();
      releases.current.delete(key);
    }
  }, [delisted]);
  const show = (image: VerifiedImage) => {
    if (open === null || delisted.has(image.original)) return;
    const stop = new AbortController();
    const key = keyOf(image);
    running.current.set(key, stop);
    set(key, LOADING);
    void open(image, stop.signal).then((frame) => {
      if (running.current.get(key) !== stop) {
        if (frame?.kind === "shown") frame.image.release();
        return;
      }
      running.current.delete(key);
      if (frame === null) return;
      if (frame.kind === "shown" && delistedNow.current.has(image.original)) {
        frame.image.release();
        return;
      }
      if (frame.kind === "shown") {
        releases.current.set(key, {
          original: image.original,
          release: frame.image.release,
        });
        if (!frame.known) setSeen((now) => new Set(now).add(key));
      }
      set(key, frame);
    });
  };
  const clear = (image: VerifiedImage) => {
    const key = keyOf(image);
    const frame = frames.get(key);
    if (frame?.kind !== "shown") return;
    const { known: _, ...shown } = frame;
    set(key, shown);
    setSeen((now) => new Set(now).add(key));
  };
  const frameOf = (image: VerifiedImage): Frame =>
    delisted.has(image.original)
      ? { kind: "failed", failure: "delisted" }
      : (frames.get(keyOf(image)) ?? COVERED);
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
  frames,
  described,
}: {
  image: VerifiedImage;
  position: number;
  count: number;
  frames: ImageFrames;
  described: boolean;
}) {
  const t = useText();
  const at = { position, count };
  const alt = altOf(image.altText);
  return (
    <CoveredImage
      image={image}
      frames={frames}
      ratio={ratioOf(image.aspectRatio)}
      testID={`image-${position}`}
      words={{
        title: t("case.image", at),
        covered: t("case.image_label_covered", at),
        shown:
          alt === null
            ? t("case.image_label_no_alt", at)
            : t("case.image_label_alt", { ...at, alt }),
        loading: t("case.image_loading", at),
        missing: t(FAILURES.missing),
        show: t("case.image_show", at),
        cover: t("case.image_cover", at),
        clear: t("case.image_clear", at),
      }}
    >
      {described && <AltText text={image.altText} />}
    </CoveredImage>
  );
}

/**
 * The photo of the reported message `id`, the one with `number`. What its
 * sender wrote with it is the text of the message. The hub knows no ratio of
 * it, so the frame is square until the photo shows.
 */
export function PhotoOfMessage({
  id,
  mediaType,
  number,
  frames,
}: {
  id: string;
  mediaType: string;
  number: number;
  frames: ImageFrames;
}) {
  const t = useText();
  const at = { number };
  return (
    <CoveredImage
      image={{
        ...{ block: number, original: id, mediaType, size: 0, locations: [] },
        ...{ altText: null, aspectRatio: 1, hub: null },
      }}
      frames={frames}
      ratio={null}
      testID={`photo-${number}`}
      words={{
        title: t("case.photo", at),
        covered: t("case.photo_covered", at),
        shown: t("case.photo", at),
        loading: t("case.photo_loading", at),
        missing: t("case.photo_missing"),
        show: t("case.photo_show", at),
        cover: t("case.photo_cover", at),
      }}
    />
  );
}

/**
 * An image under its title, covered until it is shown, in `ratio` or else its
 * own. `clear` names the button for one that a list of known pictures knows,
 * which no photo of a message is.
 */
function CoveredImage({
  image,
  frames,
  ratio,
  testID,
  words,
  children,
}: {
  image: VerifiedImage;
  frames: ImageFrames;
  ratio: number | null;
  testID: string;
  words: Record<
    "title" | "covered" | "shown" | "loading" | "missing" | "show" | "cover",
    string
  > & {
    readonly clear?: string;
  };
  children?: ReactNode;
}) {
  const t = useText();
  const theme = useTheme();
  const frame = frames.frameOf(image);
  const shown = frame.kind === "shown" ? frame.image : null;
  const known = frame.kind === "shown" && frame.known === true;
  const status =
    frame.kind === "covered"
      ? t("case.image_covered")
      : frame.kind === "loading"
        ? words.loading
        : frame.kind === "failed"
          ? frame.failure === "missing"
            ? words.missing
            : t(FAILURES[frame.failure])
          : known
            ? t("case.image_known")
            : frame.preview
              ? t("case.image_preview")
              : null;
  const delisted = frame.kind === "failed" && frame.failure === "delisted";
  return (
    <View style={{ gap: theme.space.xs }} testID={testID}>
      <Text variant="caption" tone="muted">
        {words.title}
      </Text>
      <Blurred on={known}>
        <Photo
          ratio={ratio ?? (shown === null ? 1 : shown.width / shown.height)}
          maxHeight={PHOTO_MAX_HEIGHT}
          label={shown === null ? words.covered : words.shown}
          {...(shown !== null && {
            uri: shown.uri,
            size: { width: shown.width, height: shown.height },
          })}
          testID={`${testID}-frame`}
        />
      </Blurred>
      <Text aria-live="polite">{status}</Text>
      {children}
      {!delisted && (
        <View style={{ flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm }}>
          <PillButton
            label={frame.kind === "covered" ? words.show : words.cover}
            onPress={() => (frame.kind === "covered" ? frames.show(image) : frames.cover(image))}
          />
          {known && words.clear !== undefined && (
            <PillButton label={words.clear} onPress={() => frames.clear(image)} />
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
