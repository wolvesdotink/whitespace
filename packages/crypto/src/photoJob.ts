/** What the worker gets. It answers with the file, or `null` if there is none. */
export interface PhotoJob {
  readonly module: WebAssembly.Module;
  /** At most 2160 pixels on a side, and nothing transparent. */
  readonly photo: ImageBitmap;
}
