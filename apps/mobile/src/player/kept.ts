import { placed } from "./media";

/** A file where the player can read it. */
export type Placed = { readonly address: string; readonly remove: () => void };

/** Plays a file of this device by `play`, which gets its address for as long as it is attached. */
export function attachKept(
  file: () => Promise<Uint8Array | null>,
  play: (address: string) => () => void,
  failed: () => void,
): () => void {
  let ended = false;
  let end = () => {};
  const begin = async () => {
    const bytes = await file();
    if (bytes === null) throw new Error("the file is gone");
    if (ended) return;
    const { address, remove } = await placed(bytes);
    if (ended) return remove();
    let detach = () => {};
    // Before it plays, since it can fail at once.
    end = () => {
      detach();
      remove();
    };
    try {
      detach = play(address);
    } catch (error) {
      end();
      throw error;
    }
  };
  void begin().catch(() => {
    if (!ended) failed();
  });
  return () => {
    ended = true;
    end();
  };
}
