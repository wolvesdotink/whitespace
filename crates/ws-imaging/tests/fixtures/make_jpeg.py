"""Writes the JPEG fixtures of the ws-imaging tests.

Run from this directory with Python 3 and Pillow:

    python3 -I make_jpeg.py

The images are drawn here from arithmetic, so nothing in them comes from
elsewhere. Pillow writes a JFIF header and no other metadata. The tests add
EXIF, XMP and other segments in code where they need them.
"""

from PIL import Image


def gradient(width, height):
    image = Image.new("RGB", (width, height))
    image.putdata(
        [
            ((x * 255) // (width - 1), (y * 255) // (height - 1), 128)
            for y in range(height)
            for x in range(width)
        ]
    )
    return image


def main():
    rgb = gradient(16, 12)
    rgb.save("baseline.jpg", quality=90)
    rgb.save("progressive.jpg", quality=90, progressive=True)
    rgb.convert("L").save("grey.jpg", quality=90)
    rgb.convert("CMYK").save("cmyk.jpg", quality=90)


if __name__ == "__main__":
    main()
