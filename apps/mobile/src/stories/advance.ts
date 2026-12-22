import { graphemes } from "@whitespace/ui";
import { useEffect, useEffectEvent, useRef } from "react";

// 60 ms a character is 1000 characters a minute, about 180 words of English
// at 5.5 characters a word with its space: below the 238 words a minute that
// adults read on average (Brysbaert 2019, "How many words do we read per
// minute?"), so a slower reader keeps up. Characters, not words, so a
// language written without spaces gets its time too.
const MS_PER_CHARACTER = 60;
// A story of a few words stays long enough to be seen at all: 83 characters.
const SHORTEST_MS = 5_000;
// 1000 characters, about what the frame shows at once in body type on a
// 360 pt wide phone. A longer text scrolls in the frame, where the timer
// cannot tell how far the person read; they press Pause.
const LONGEST_MS = 60_000;

/** How long an image story shows before the viewer moves on by itself. */
export const IMAGE_STORY_MS = 5_000;

/** How long a text story shows before the viewer moves on by itself. */
export function readingTimeMs(text: string): number {
  return Math.min(LONGEST_MS, Math.max(SHORTEST_MS, graphemes(text).length * MS_PER_CHARACTER));
}

/** What the advance timer needs of the story on screen. */
export type AdvanceStory = {
  readonly id: string;
  readonly ms: number;
  /**
   * Whether the story is ready to use its time. A text story is always
   * ready; an image story is ready once its picture shows. While not
   * ready the timer stands still, as if paused.
   */
  readonly ready: boolean;
};

/**
 * Calls `onEnd` once `story` has shown for its time while not `paused`
 * and `story.ready`. A pause keeps the time left; another story starts
 * its own time, also when the person comes back to one shown before.
 * It sends nothing.
 */
export function useAdvance(
  story: AdvanceStory | undefined,
  paused: boolean,
  onEnd: () => void,
): void {
  const end = useEffectEvent(onEnd);
  // The time left of the story on screen.
  const left = useRef<{ id: string; ms: number } | null>(null);
  const id = story?.id;
  const ms = story?.ms;
  const ready = story?.ready ?? false;
  useEffect(() => {
    if (id === undefined || ms === undefined) return;
    // A story that comes on screen, paused or not, starts its own time.
    if (left.current?.id !== id) left.current = { id, ms };
    if (paused || !ready) return;
    const current = left.current;
    const begun = performance.now();
    const timer = setTimeout(() => end(), current.ms);
    return () => {
      clearTimeout(timer);
      current.ms -= performance.now() - begun;
    };
  }, [id, ms, paused, ready]);
}
