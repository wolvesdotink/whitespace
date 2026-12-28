import { useEffect, useState } from "react";
import type { VisitorApi } from "../session/controller";
import { ImageStore } from "../state/images";

/** The images of one visitor's page, in memory and released with the page. */
export function useVisitorImages(api: VisitorApi): ImageStore {
  const [images] = useState(
    () => new ImageStore(api.readImage, { relay: api.relayImage, preview: api.readPreview }),
  );
  useEffect(() => () => images.end(), [images]);
  return images;
}
