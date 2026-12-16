/**
 * A display name or handle to go inside a sentence: between U+2068 FIRST
 * STRONG ISOLATE and U+2069 POP DIRECTIONAL ISOLATE, as the API asks of
 * whoever shows a display name inside other text. A right-to-left name
 * then keeps its own order and cannot reorder the words around it. Stored
 * values never hold these characters. A name shown on its own needs none.
 */
export function isolate(text: string): string {
  return `⁨${text}⁩`;
}
