// The web build's camera: a stream the page draws into a `<video>`, and one
// frame of it as the photo. The frame goes through a canvas, which holds
// pixels alone.

import { type Camera, type Facing, SHOT_NAME, type Shot, type Viewfinder } from "./camera";

/** How long a camera may take to give its first picture. */
const START_MS = 15_000;

/** The camera, where this browser gives a page one: over HTTPS, and with a device API. */
export function webCamera(): Camera | undefined {
  // The types promise it also where the page is not served over HTTPS.
  const devices: MediaDevices | undefined = navigator.mediaDevices;
  if (devices?.getUserMedia === undefined) return undefined;
  return {
    isSystem: false,
    asks: async () => {
      try {
        const { state } = await navigator.permissions.query({ name: "camera" });
        return state !== "granted";
      } catch {
        // Some browsers do not know the name.
        return true;
      }
    },
    open: (_use, facing = "environment") => open(devices, facing),
    left: async () => null,
  };
}

async function open(devices: MediaDevices, facing: Facing): Promise<Shot> {
  const shot = await openVideo({
    facingMode: facing,
    width: { ideal: 3840 },
    height: { ideal: 2160 },
  });
  if (shot.kind !== "video") return shot;
  try {
    const cameras = (await devices.enumerateDevices()).filter(({ kind }) => kind === "videoinput");
    return { kind: "viewfinder", finder: finderOf(shot, cameras.length) };
  } catch {
    shot.stop();
    return { kind: "none" };
  }
}

/** A camera that is on, and what it sees. */
export type Video = {
  readonly kind: "video";
  readonly video: HTMLVideoElement;
  readonly track: MediaStreamTrack | undefined;
  /** Turns the camera off. */
  readonly stop: () => void;
};

/** Turns on the camera that fits `wanted`, once the person allows it. */
export async function openVideo(
  wanted: MediaTrackConstraints,
): Promise<Video | { readonly kind: "refused" | "none" }> {
  const devices: MediaDevices | undefined = navigator.mediaDevices;
  if (devices?.getUserMedia === undefined) return { kind: "none" };
  let stream: MediaStream;
  try {
    // Without sound: the browser then does not ask for the microphone.
    stream = await devices.getUserMedia({ video: wanted });
  } catch (error) {
    const name = error instanceof DOMException ? error.name : "";
    return { kind: name === "NotAllowedError" || name === "SecurityError" ? "refused" : "none" };
  }
  const video = document.createElement("video");
  const stop = () => {
    for (const track of stream.getTracks()) track.stop();
    video.srcObject = null;
    video.remove();
  };
  video.muted = true;
  video.playsInline = true;
  video.autoplay = true;
  const late = AbortSignal.timeout(START_MS);
  try {
    await new Promise((resolve, reject) => {
      video.addEventListener("loadeddata", resolve, { once: true });
      late.addEventListener("abort", reject, { once: true });
      video.srcObject = stream;
      // iPhones start a detached one only when told to.
      void video.play().catch(() => undefined);
    });
    return { kind: "video", video, track: stream.getVideoTracks()[0], stop };
  } catch {
    stop();
    return { kind: "none" };
  }
}

/** Draws what the camera sees into `place`, from now on. */
export function showVideo({ video, track }: Video, place: HTMLElement, label: string): void {
  video.setAttribute("aria-label", label);
  const mirrored = track?.getSettings().facingMode !== "environment";
  Object.assign(video.style, {
    display: "block",
    width: "100%",
    // The shape of the picture, also after the phone turns, up to the place's.
    maxHeight: "inherit",
    objectFit: "contain",
    // As in a mirror. A photo is as others see the person.
    transform: mirrored ? "scaleX(-1)" : "",
  });
  place.append(video);
  // Moving it in the page paused it.
  void video.play().catch(() => undefined);
}

function finderOf(shot: Video, cameras: number): Viewfinder {
  const { video, track, stop } = shot;
  // A computer's camera names no way it looks, and has no other side.
  const looks = track?.getSettings().facingMode;
  return {
    show: (place, label) => showVideo(shot, place, label),
    shoot: async () => {
      const canvas = document.createElement("canvas");
      canvas.width = video.videoWidth;
      canvas.height = video.videoHeight;
      canvas.getContext("2d", { alpha: false })?.drawImage(video, 0, 0);
      // At full quality: the copy that is published is written once more.
      const blob = await new Promise<Blob | null>((resolve) =>
        canvas.toBlob(resolve, "image/jpeg", 1),
      );
      canvas.width = 0;
      canvas.height = 0;
      return blob === null ? null : { name: SHOT_NAME, blob };
    },
    other: cameras < 2 || looks === undefined ? null : looks === "user" ? "environment" : "user",
    onEnd: (listener) => track?.addEventListener("ended", listener, { once: true }),
    stop,
  };
}
