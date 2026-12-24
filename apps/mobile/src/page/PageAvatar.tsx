import { Avatar, type AvatarSize } from "@whitespace/ui";
import {
  createContext,
  type ReactNode,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useSyncExternalStore,
} from "react";
import { useReaderApi } from "../session/SessionProvider";
import { type PagePicture, type PictureStore, picturesFor } from "../state/pictures";

const never = () => () => undefined;
const nothing = () => 0;

/** The pictures of whoever reads. Without it every page shows its initials. */
export const PicturesContext = createContext<PictureStore | null>(null);

/** Gives the screens below it the pictures of the session's account, or of a visitor. */
export function Pictures({ children }: { children: ReactNode }) {
  const api = useReaderApi();
  return (
    <PicturesContext value={api === null ? null : picturesFor(api)}>{children}</PicturesContext>
  );
}

/** The address to draw `picture` from, once this place on screen has it. */
function usePicture(picture: PagePicture | undefined): string | undefined {
  const store = useContext(PicturesContext);
  // A new object with the same members is the same picture.
  const { page, id, member } = picture ?? {};
  const wanted = useMemo(
    () => (page && id ? { page, id, ...(member && { member }) } : null),
    [page, id, member],
  );
  useEffect(() => (wanted === null ? undefined : store?.want(wanted)), [store, wanted]);
  const read = useCallback(
    () => (wanted === null ? undefined : store?.uriOf(wanted)),
    [store, wanted],
  );
  return useSyncExternalStore(store?.subscribe ?? never, read);
}

/** What gives the address of each of `pictures`, a list that is the same object until it changes. */
export function usePictures(
  pictures: readonly PagePicture[],
): (picture: PagePicture) => string | undefined {
  const store = useContext(PicturesContext);
  useEffect(() => {
    const wanted = pictures.map((picture) => store?.want(picture));
    return () => {
      for (const release of wanted) release?.();
    };
  }, [store, pictures]);
  useSyncExternalStore(store?.subscribe ?? never, store?.arrived ?? nothing);
  return (picture) => store?.uriOf(picture);
}

/**
 * The picture of a person, an organisation or a project beside its name, which
 * screen readers read: the initials until it is here, for a page without one
 * and for one that cannot be read, in the same place and size. Nothing is
 * drawn on it, so what looks like a mark of Whitespace there is none.
 */
export function PageAvatar({
  name,
  picture,
  size = "small",
}: {
  name: string;
  picture?: PagePicture | undefined;
  size?: AvatarSize;
}) {
  const uri = usePicture(picture);
  return (
    <Avatar testID="page-avatar" name={name} size={size} {...(uri !== undefined && { uri })} />
  );
}
