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
  let stream: MediaStream;
  try {
    // Without sound: the browser then does not ask for the microphone.
    stream = await devices.getUserMedia({
      video: { facingMode: facing, width: { ideal: 3840 }, height: { ideal: 2160 } },
    });
  } catch (error) {
    const name = error instanceof DOMException ? error.name : "";
    return { kind: name === "NotAllowedError" || name === "SecurityError" ? "refused" : "none" };
  }
  const stop = () => {
    for (const track of stream.getTracks()) track.stop();
  };
  const video = document.createElement("video");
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
    const cameras = (await devices.enumerateDevices()).filter(({ kind }) => kind === "videoinput");
    const [track] = stream.getVideoTracks();
    return { kind: "viewfinder", finder: finderOf(video, track, cameras.length, stop) };
  } catch {
    stop();
    return { kind: "none" };
  }
}

function finderOf(
  video: HTMLVideoElement,
  track: MediaStreamTrack | undefined,
  cameras: number,
  stop: () => void,
): Viewfinder {
  // A computer's camera names no way it looks, and has no other side.
  const looks = track?.getSettings().facingMode;
  return {
    show: (place, label) => {
      video.setAttribute("aria-label", label);
      const mirrored = looks !== "environment";
      Object.assign(video.style, {
        display: "block",
        width: "100%",
        // The shape of the picture, also after the phone turns, up to the place's.
        maxHeight: "inherit",
        objectFit: "contain",
        // As in a mirror. The photo is as others see the person.
        transform: mirrored ? "scaleX(-1)" : "",
      });
      place.append(video);
      // Moving it in the page paused it.
      void video.play().catch(() => undefined);
    },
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
    stop: () => {
      stop();
      video.srcObject = null;
      video.remove();
    },
  };
}
