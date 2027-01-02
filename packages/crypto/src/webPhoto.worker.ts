// Encodes one photo as AVIF, in a worker that the page ends after it.

import type { PhotoJob } from "./photoJob.ts";

self.onmessage = ({ data }: MessageEvent<PhotoJob>) => {
  let file: Uint8Array<ArrayBuffer> | null = null;
  try {
    file = encode(data);
  } catch {
    // A trap of the encoder, or no memory. The JPEG goes out.
  }
  postMessage(file);
};

function encode({ module, photo }: PhotoJob): Uint8Array<ArrayBuffer> | null {
  const { width, height } = photo;
  const canvas = new OffscreenCanvas(width, height);
  const context = canvas.getContext("2d", { alpha: false, willReadFrequently: true });
  if (context === null) return null;
  context.drawImage(photo, 0, 0);
  photo.close();
  const { data: pixels } = context.getImageData(0, 0, width, height);
  // Frees its pixels while the encoder works.
  canvas.width = 0;
  canvas.height = 0;

  // The C library inside names functions of a system. The encoder calls none.
  const none = () => {
    throw new Error("the encoder gets no system");
  };
  const system = WebAssembly.Module.imports(module).map(({ name }) => [name, none]);
  const { exports } = new WebAssembly.Instance(module, {
    wasi_snapshot_preview1: Object.fromEntries(system),
  });
  const { memory, _initialize: start } = exports;
  const { ws_photo_room: room, ws_photo_encode_rgba: run, ws_photo_file: place } = exports;
  const isWhole =
    memory instanceof WebAssembly.Memory &&
    typeof start === "function" &&
    typeof room === "function" &&
    typeof run === "function" &&
    typeof place === "function";
  if (!isWhole) return null;
  start();
  const at = Number(room(width, height));
  if (at === 0) return null;
  new Uint8Array(memory.buffer, at, pixels.length).set(pixels);
  const size = Number(run(width, height));
  // The memory has grown, so it is another buffer now. The copy is what travels.
  return size === 0 ? null : new Uint8Array(memory.buffer, Number(place()), size).slice();
}
