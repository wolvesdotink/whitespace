// The frame an image is shown in: the aspect ratio its author signed.

/**
 * Width over height of an aspect ratio code (posts protocol section 8.4).
 * A verified image block holds a known code, so any other is a fault. A
 * test ties the table to `AspectRatio` in `crates/ws-protocol`.
 */
export function ratioOf(code: number): number {
  switch (code) {
    case 1:
      return 1;
    case 2:
      return 4 / 5;
    case 3:
      return 3 / 4;
    case 4:
      return 9 / 16;
    case 5:
      return 4 / 3;
    case 6:
      return 16 / 9;
    default:
      throw new Error("an aspect ratio code this version does not know");
  }
}
