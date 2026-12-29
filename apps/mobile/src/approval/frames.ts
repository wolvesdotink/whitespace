/** One picture of the camera: how bright each pixel is, row by row. It stays in memory. */
export type Frame = {
  readonly luma: Uint8Array;
  readonly width: number;
  readonly height: number;
};

/** The longest side of a picture that is looked at. The code fills a good part of it. */
export const LONGEST = 1280;

/** Between two pictures, in milliseconds, so that a slow phone still draws what its camera sees. */
const PAUSE_MS = 100;

/** Why the camera gives no picture: the person does not allow it, or there is none to be had. */
export type NoCamera = "refused" | "none";

export type ScannerViewProps = {
  /** Looks at a picture and says whether it was the one. Then no other comes. */
  readonly read: (frame: Frame) => boolean;
  readonly onEnd: (why: NoCamera) => void;
  /** What the picture is, for a screen reader. */
  readonly label: string;
};

/** Gives `read` one picture after the other, until one was right or `signal` aborts. */
export async function lookAt(
  next: () => Promise<Frame | null>,
  read: (frame: Frame) => boolean,
  signal: AbortSignal,
): Promise<void> {
  while (!signal.aborted) {
    const frame = await next();
    if (signal.aborted || (frame !== null && read(frame))) return;
    await new Promise((resolve) => setTimeout(resolve, PAUSE_MS));
  }
}
