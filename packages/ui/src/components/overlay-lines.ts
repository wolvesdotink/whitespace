import { createContext } from "react";

/**
 * The line limit for text in an overlay on a photo. `MediaCard` sets it for
 * its top and bottom edges, and `Pill` truncates to it. Outside an overlay it
 * is `null` and text wraps freely.
 */
export const OverlayLines = createContext<number | null>(null);
