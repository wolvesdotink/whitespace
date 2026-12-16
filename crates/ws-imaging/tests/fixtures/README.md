# Test fixtures

Every test image is made here or in `tests/common/mod.rs`. Nothing comes from elsewhere.

| File | How it was made |
|---|---|
| `baseline.jpg` | `make_jpeg.py`: a 16 by 12 gradient (red grows to the right, green downwards, blue 128), baseline JPEG at quality 90 with 4:2:0 chroma subsampling |
| `progressive.jpg` | `make_jpeg.py`: the same gradient as a progressive JPEG |
| `grey.jpg` | `make_jpeg.py`: the gradient in grey, one component |
| `cmyk.jpg` | `make_jpeg.py`: the gradient converted to CMYK, four components with an Adobe marker |

`make_jpeg.py` ran once with Python 3.14 and Pillow 12.1.1, which writes a JFIF header and no other metadata. Running it again with another Pillow or libjpeg may give other bytes; the pinned values in `tests/hints.rs` then change too.

The PNG, APNG and WebP images of the tests are drawn and encoded in code, with the png and image-webp crates, in `tests/common/mod.rs`. EXIF, XMP, IPTC, ICC and text blocks are added in code as well.

`hints_reference.py` is an independent implementation of the display hints in plain Python. It printed the known answers in `tests/hints.rs`:

```sh
python3 -I hints_reference.py
```
