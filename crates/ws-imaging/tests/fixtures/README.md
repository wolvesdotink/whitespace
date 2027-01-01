# Test fixtures

Every test image is made here, in `tests/common/mod.rs` or in `tests/inspect.rs`. Nothing comes from elsewhere.

| File | How it was made |
|---|---|
| `baseline.jpg` | `make_jpeg.py`: a 16 by 12 gradient (red grows to the right, green downwards, blue 128), baseline JPEG at quality 90 with 4:2:0 chroma subsampling |
| `progressive.jpg` | `make_jpeg.py`: the same gradient as a progressive JPEG. The walk refuses it; a test checks that, and the property tests mutate it |
| `grey.jpg` | `make_jpeg.py`: the gradient in grey, one component |
| `cmyk.jpg` | `make_jpeg.py`: the gradient converted to CMYK, four components with an Adobe marker. The walk refuses it; a test checks that |
| `still-720x108.obu` | A 720 by 108 gradient in YUV4MPEG2 with full range, encoded by aomenc 3.13.1 with the command line of `deploy/files/ws-avif@.service` |

`make_jpeg.py` ran once with Python 3.14 and Pillow 12.1.1, which writes a JFIF header and no other metadata. Running it again with another Pillow or libjpeg may give other bytes; the pinned values in `tests/hints.rs` then change too.

The PNG, APNG and WebP images of the tests are drawn and encoded in code, with the png and image-webp crates, in `tests/common/mod.rs`. EXIF, XMP, IPTC, ICC and text blocks are added in code as well. Inputs no encoder writes are built byte by byte there and in `tests/inspect.rs`: JPEGs with several sequential scans, odd sampling, progressive scans, damaged restart intervals or missing data, marker by marker, and a lossless WebP that names many Huffman groups, bit by bit.

`hints_reference.py` is an independent implementation of the display hints in plain Python. It lists the grey levels of `grey.jpg` as Pillow 12.1.1 decodes them, which the crate's decoder gives exactly. It printed the known answers in `tests/hints.rs`:

```sh
python3 -I hints_reference.py
```

`make_reference.py` builds the cases of `src/reference.rs`, which compare the crate's pixels with Pillow's: JPEGs written by its own small encoder (any sampling, scan script, restart interval, colour transform and padding of edge blocks) and by Pillow, PNGs of every colour type and depth written by its own encoder, and WebPs written by Pillow, plus a raw alpha plane for each filter. It decodes each with Pillow 12.1.1 (libjpeg-turbo 2.1.5, libwebp 1.5.0) and prints one line per case to `reference.txt`: the file in hex, and a hash of the pixels Pillow gives, which the crate's must equal, or the refusal the walk must give. Its header says what each check means. The test needs neither Pillow nor Python:

```sh
python3 -I make_reference.py > reference.txt
```

`sweep.py` runs the larger comparison behind the cases: about 20,000 JPEG files of every sampling, size up to 20 by 20 and more, padding, restart interval, table and bound, and Pillow's own output at every quality, or a differential fuzz of random files for a given number of seconds. It writes them to a scratch directory, has the crate decode them through the ignored test `reference::sweep`, and checks that each accepted file decodes to exactly Pillow's pixels and each other file is refused. It needs Pillow and a Rust toolchain:

```sh
python3 -I sweep.py sweep
python3 -I sweep.py fuzz 1200
```
