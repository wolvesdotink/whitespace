// Stands in for @ubjs/react-native in Node: `globalThis.uniffi` over
// @ubjs/node, with the string helpers that the React Native player adds.

import { rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { FfiType } from "@ubjs/core";
import { UniffiNativeModule } from "@ubjs/node";
import { handedBy } from "../src/rootStorageKey.ts";

const target = process.env["CARGO_TARGET_DIR"] ?? join(__dirname, "../../../target");
const ending = process.platform === "darwin" ? "dylib" : "so";
const library = UniffiNativeModule.open(join(target, `debug/examples/libnode_library.${ending}`));

const helper = "ubrn_uniffi_internal_fn_func_ffi__";
const text = (bytes: Uint8Array) => new TextDecoder().decode(bytes);
const helpers = {
  [`${helper}string_to_buffer`]: (value: string) => new TextEncoder().encode(value),
  [`${helper}string_to_byte_length`]: (value: string) => Buffer.byteLength(value),
  [`${helper}string_from_buffer`]: text,
  [`${helper}read_string_from_buffer`]: (
    buffer: { arrayBuffer: ArrayBuffer },
    offset: number,
    length: number,
  ) => text(new Uint8Array(buffer.arrayBuffer, offset, length)),
};

Object.assign(globalThis, {
  uniffi: {
    open: () => ({
      register: (definitions: Parameters<typeof library.register>[0]) => ({
        ...library.register(definitions),
        ...helpers,
      }),
    }),
  },
});

const entry = library.register({
  symbols: {
    rustbuffer_alloc: "ffi_ws_native_rustbuffer_alloc",
    rustbuffer_free: "ffi_ws_native_rustbuffer_free",
    rustbuffer_from_bytes: "ffi_ws_native_rustbuffer_from_bytes",
  },
  structs: {},
  callbacks: {},
  functions: {
    ws_native_test_unlock: { args: [FfiType.UInt8], ret: FfiType.UInt8, hasRustCallStatus: false },
    ws_native_test_hand_root: { args: [], ret: FfiType.UInt8, hasRustCallStatus: false },
  },
});

/** Opens the storage of this process, as the app's Swift and Kotlin code does. */
export function unlock(newRootKey = false): void {
  const done = entry["ws_native_test_unlock"]?.(newRootKey ? 1 : 0);
  if (done !== 1) throw new Error("the storage did not open");
}

/** Hands over the key of the root key for one use, as they do. */
export function handRootKey(): void {
  if (entry["ws_native_test_hand_root"]?.() !== 1) throw new Error("the storage is not open");
}

unlock();
handedBy(handRootKey);

afterAll(() => {
  rmSync(join(tmpdir(), `ws-native-${process.pid}`), { recursive: true, force: true });
});
