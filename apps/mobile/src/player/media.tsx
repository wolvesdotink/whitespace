// What shows and plays a recording in a browser: the element of the page.

export { attach } from "@whitespace/crypto/feed";
export { Player } from "@whitespace/ui/player";

/** Whether this build plays the videos and sounds of posts, and those of stories. */
export const PLAYS = true;
export const PLAYS_STORIES = true;

/** Plays a file of this device by `play`, which gets an address in this page for as long as it is attached. */
export function attachKept(
  file: () => Promise<Blob | null>,
  play: (address: string) => () => void,
  failed: () => void,
): () => void {
  let ended = false;
  let end = () => {};
  void file()
    .catch(() => null)
    .then((blob) => {
      if (ended) return;
      if (blob === null) return failed();
      const address = URL.createObjectURL(blob);
      const detach = play(address);
      end = () => {
        detach();
        URL.revokeObjectURL(address);
      };
    });
  return () => {
    ended = true;
    end();
  };
}
