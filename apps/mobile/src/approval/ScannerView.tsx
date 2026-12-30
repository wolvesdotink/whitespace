// The camera of a browser, for the code of an approval. It is on while the
// view is on the page. Its pictures go through one canvas and nowhere else.

import { useTheme, webElement } from "@whitespace/ui";
import { type RefObject, useEffect, useRef } from "react";
import { View } from "react-native";
import type { FocusTarget } from "../components/focus";
import { useLatest } from "../page/LikeControl";
import { openVideo, showVideo, webCamera } from "../photos/webCamera";
import { type Frame, LONGEST, lookAt, type ScannerViewProps } from "./frames";

/** Whether somebody may be asked for the permission, so that the page says first what it is for. */
export const cameraAsks = async (): Promise<boolean> => (await webCamera()?.asks()) ?? false;

/** Asks for the permission. A browser does so itself, as its camera starts. */
export const askForCamera = async (): Promise<boolean> => true;

export function ScannerView(props: ScannerViewProps) {
  const theme = useTheme();
  const place = useRef<FocusTarget>(null);
  const to = useLatest(props);
  useEffect(() => {
    const stop = new AbortController();
    void look(webElement(place.current), to, stop.signal);
    return () => stop.abort();
  }, [to]);
  return (
    <View
      ref={place}
      testID="viewfinder"
      style={{
        maxHeight: 360,
        overflow: "hidden",
        borderRadius: theme.radius.panel,
        backgroundColor: theme.colors.launch,
      }}
    />
  );
}

/** Turns the camera on, draws it into `place` and looks at what it sees, until `signal` aborts. */
async function look(
  place: HTMLElement | null,
  to: RefObject<ScannerViewProps>,
  signal: AbortSignal,
): Promise<void> {
  const shot = await openVideo({
    facingMode: "environment",
    width: { ideal: LONGEST },
    height: { ideal: 720 },
  });
  if (shot.kind !== "video") {
    if (!signal.aborted) to.current.onEnd(shot.kind);
    return;
  }
  // The question for the permission can outlast the page.
  if (signal.aborted || place === null) return shot.stop();
  signal.addEventListener("abort", shot.stop);
  const ended = () => {
    if (!signal.aborted) to.current.onEnd("none");
  };
  shot.track?.addEventListener("ended", ended, { once: true });
  try {
    showVideo(shot, place, to.current.label);
    const canvas = document.createElement("canvas");
    const next = async () => frameOf(shot.video, canvas);
    await lookAt(next, (frame) => to.current.read(frame), signal);
  } finally {
    shot.stop();
  }
}

function frameOf(video: HTMLVideoElement, canvas: HTMLCanvasElement): Frame | null {
  const scale = Math.min(1, LONGEST / Math.max(video.videoWidth, video.videoHeight));
  const width = Math.round(video.videoWidth * scale);
  const height = Math.round(video.videoHeight * scale);
  if (canvas.width !== width) canvas.width = width;
  if (canvas.height !== height) canvas.height = height;
  const context = canvas.getContext("2d", { alpha: false, willReadFrequently: true });
  if (context === null || width === 0 || height === 0) return null;
  context.drawImage(video, 0, 0, width, height);
  const { data } = context.getImageData(0, 0, width, height);
  // Green carries most of the brightness, and the code is black on white.
  const luma = new Uint8Array(width * height);
  for (let i = 0; i < luma.length; i++) luma[i] = data[4 * i + 1] ?? 0;
  return { luma, width, height };
}
