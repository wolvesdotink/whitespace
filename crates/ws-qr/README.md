# ws-qr

Draws the QR code with which a device that is signed in lets a new one in, and finds it in a camera's picture. [Section 22.1 of the identity protocol](../../docs/protocol/identity.md#221-the-code) defines its shape: version 6, error correction level M, one alphanumeric segment.

```rust
let modules = ws_qr::draw(text)?;              // 41 rows of 41 modules, true for a dark one
let text = ws_qr::read(&luma, width, height)?; // one byte of brightness for each pixel
```

- `read` knows this shape alone. It finds the code dark on light at any angle, tilted, blurred up to most of a module, and with modules of 3 pixels or more. A code that fills half the height of a picture of 480 pixels is large enough.
- A picture comes from a camera, and what stands before it from anybody. `read` never panics, and its work is bounded by the number of pixels, at most `MAX_PIXELS`, whatever they show.
- What it returns is any text that such a code can hold. `ws_protocol::identity::ApprovalCode` decides whether it is an approval code.

## Decisions

- **A reader of our own.** Rejected, for what a picture made on purpose does to them:
  - `rqrr` 0.11.0: a small picture that fuzzing found kept it busy for over a minute in a sanitizer build, because its search for the small square walks a spiral whose size the picture chooses. A caller cannot bound that from outside, and in the browser it stops the page.
  - `quircs` 0.10.3: it panics on an overflow in the first seconds of fuzzing, which ends the WebAssembly module.
  - `rxing`: a reader of every barcode, many times the size of ours. `bardecoder`: without a release since 2023. `zxing-cpp` and `zbar-rust`: C++ and C, the latter under the LGPL.
- **One shape instead of every QR code.** Rejected: the general standard with its 40 sizes and four modes, most of which nobody shows us, and each of which is one more thing for a stranger's picture to reach.
- **`qrcodegen` draws.** Rejected: drawing by our own code as well, whose mistakes the reader would share, so that the tests would not see them.
- **Several places are tried for the small square, and the one whose fixed pattern fits best wins.** Rejected: to search the picture for that square, which is lost first when the camera stands at an angle.
