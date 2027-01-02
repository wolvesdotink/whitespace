// A photo as AVIF in the browser, from the pixels that the app also makes the
// JPEG of. The encoder is a WebAssembly module of its own (crates/ws-photo-web),
// which arrives when the first photo needs it. Each photo gets a worker that ends
// with it: 100 MB go at once, and a worker is the only thing that can be stopped.

/// <reference path="./wasm.d.ts" />
import address from "./generated/photo.wasm";
import { once } from "./once.ts";
import type { PhotoJob } from "./photoJob.ts";

/**
 * The most milliseconds for one photo. A desktop takes about one second, so a
 * device that takes ten is slower than people write, and the JPEG is there.
 */
const MOST = 10_000;

/**
 * Whether a photo took longer while somebody saw the page. The next one would
 * too, so the page tries none until it is loaded again.
 */
let isTooSlow = false;

/** The smallest module with an instruction of SIMD, without which the encoder does not start. */
const SIMD = [
  [0, 97, 115, 109, 1, 0, 0, 0],
  [1, 5, 1, 96, 0, 1, 123],
  [3, 2, 1, 0],
  [10, 10, 1, 8, 0, 65, 0, 253, 15, 253, 98, 11],
].flat();

/**
 * The encoder, which the first call fetches and later ones share. Rejects if it
 * does not arrive, and then the next call tries again. In a browser that cannot
 * run it, it rejects without a request, and after a photo that took too long.
 */
export async function loadPhotoEncoder() {
  if (isTooSlow) throw new Error("this device is too slow for the encoder");
  return load();
}

const load = once(async () => {
  if (typeof OffscreenCanvas === "undefined" || !WebAssembly.validate(new Uint8Array(SIMD))) {
    throw new Error("this browser cannot run the encoder");
  }
  // The compiled module keeps its machine code, so no later worker compiles it.
  const module = await WebAssembly.compileStreaming(fetch(address));
  return (photo: ImageBitmap, signal: AbortSignal) => encode({ module, photo }, signal);
});

/**
 * The file of `photo`, which it takes away from the page, or `null`: after a
 * fault, after ten seconds, and once `signal` aborts. All three stop the work.
 */
async function encode(
  { module, photo }: PhotoJob,
  signal: AbortSignal,
): Promise<Uint8Array<ArrayBuffer> | null> {
  if (signal.aborted) {
    photo.close();
    return null;
  }
  // The bundler finds the worker by this very form.
  const worker = new Worker(new URL("./webPhoto.worker.ts", import.meta.url), { type: "module" });
  const ended = new AbortController();
  // A browser may hold up a page that nobody sees, which says nothing of the device.
  let wasHidden = document.hidden;
  const hide = () => {
    wasHidden = true;
  };
  document.addEventListener("visibilitychange", hide, { signal: ended.signal });
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    return await new Promise<Uint8Array<ArrayBuffer> | null>((resolve) => {
      const stop = () => resolve(null);
      signal.addEventListener("abort", stop, { signal: ended.signal });
      timer = setTimeout(() => {
        if (!wasHidden) isTooSlow = true;
        stop();
      }, MOST);
      worker.onerror = stop;
      worker.onmessageerror = stop;
      worker.onmessage = ({ data }: MessageEvent<Uint8Array<ArrayBuffer> | null>) => resolve(data);
      worker.postMessage({ module, photo } satisfies PhotoJob, [photo]);
    });
  } finally {
    clearTimeout(timer);
    ended.abort();
    worker.terminate();
  }
}
