# Notices for code that follows libjpeg-turbo

`src/baseline.rs` of this crate decodes baseline JPEG with the arithmetic of libjpeg-turbo 2.1.5, so that the hub scans exactly the pixels that libjpeg-turbo's default path gives. Its routines were written in Rust from the C source files listed below. Those files are part of the Independent JPEG Group's software with libjpeg-turbo's modifications, and they are distributed under the IJG licence, whose conditions also apply to software based on the IJG code. `README.ijg` in this folder is the IJG README file of libjpeg-turbo 2.1.5, unaltered, with the copyright and no-warranty notice.

This software is based in part on the work of the Independent JPEG Group.

## What changed against the original files

No original file is distributed here. `src/baseline.rs` is a new Rust file that follows only the routines named below: it handles 8-bit baseline and extended sequential frames with one or three components, has no scaled inverse DCT, no other colour spaces and no SIMD code, and adds bounds on coefficients and on the inverse DCT's output that the original files do not have.

## The files followed and their notices

### `jidctint.c`

Followed for `jpeg_idct_islow`: dequantisation and the inverse DCT.

```text
jidctint.c

This file was part of the Independent JPEG Group's software:
Copyright (C) 1991-1998, Thomas G. Lane.
Modification developed 2002-2018 by Guido Vollbeding.
libjpeg-turbo Modifications:
Copyright (C) 2015, 2020, D. R. Commander.
For conditions of distribution and use, see the accompanying README.ijg
file.
```

### `jdmaster.c`

Followed for `prepare_range_limit_table`: the range limit.

```text
jdmaster.c

This file was part of the Independent JPEG Group's software:
Copyright (C) 1991-1997, Thomas G. Lane.
Modified 2002-2009 by Guido Vollbeding.
libjpeg-turbo Modifications:
Copyright (C) 2009-2011, 2016, 2019, 2022, D. R. Commander.
Copyright (C) 2013, Linaro Limited.
Copyright (C) 2015, Google, Inc.
For conditions of distribution and use, see the accompanying README.ijg
file.
```

### `jdsample.c`

Followed for `h2v1_fancy_upsample`, `h2v2_fancy_upsample`, `h1v2_fancy_upsample`, the plain upsamplers and the choice between them in `jinit_upsampler`.

```text
jdsample.c

This file was part of the Independent JPEG Group's software:
Copyright (C) 1991-1996, Thomas G. Lane.
libjpeg-turbo Modifications:
Copyright 2009 Pierre Ossman <ossman@cendio.se> for Cendio AB
Copyright (C) 2010, 2015-2016, D. R. Commander.
Copyright (C) 2014, MIPS Technologies, Inc., California.
Copyright (C) 2015, Google, Inc.
Copyright (C) 2019-2020, Arm Limited.
For conditions of distribution and use, see the accompanying README.ijg
file.
```

### `jdmainct.c`

Followed for `make_funny_pointers` and `set_bottom_pointers`: the rows above and below a row group.

```text
jdmainct.c

This file was part of the Independent JPEG Group's software:
Copyright (C) 1994-1996, Thomas G. Lane.
libjpeg-turbo Modifications:
Copyright (C) 2010, 2016, D. R. Commander.
For conditions of distribution and use, see the accompanying README.ijg
file.
```

### `jdcolor.c`

Followed for `build_ycc_rgb_table` and the choice of the conversion.

```text
jdcolor.c

This file was part of the Independent JPEG Group's software:
Copyright (C) 1991-1997, Thomas G. Lane.
Modified 2011 by Guido Vollbeding.
libjpeg-turbo Modifications:
Copyright 2009 Pierre Ossman <ossman@cendio.se> for Cendio AB
Copyright (C) 2009, 2011-2012, 2014-2015, D. R. Commander.
Copyright (C) 2013, Linaro Limited.
For conditions of distribution and use, see the accompanying README.ijg
file.
```

### `jdcolext.c`

Followed for `ycc_rgb_convert` and `rgb_rgb_convert`, which `jdcolor.c` includes.

```text
jdcolext.c

This file was part of the Independent JPEG Group's software:
Copyright (C) 1991-1997, Thomas G. Lane.
libjpeg-turbo Modifications:
Copyright (C) 2009, 2011, 2015, 2023, D. R. Commander.
For conditions of distribution and use, see the accompanying README.ijg
file.
```
