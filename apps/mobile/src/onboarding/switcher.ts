import { requireOptionalNativeModule } from "expo";
import { useEffect } from "react";

let screens = 0;

/** Keeps the words out of the picture that a phone's app switcher shows and stores. */
export function useHiddenInSwitcher(): void {
  useEffect(() => {
    const native = requireOptionalNativeModule<{ hide(on: boolean): Promise<void> }>(
      "WhitespaceSwitcher",
    );
    screens += 1;
    void native?.hide(true);
    return () => {
      screens -= 1;
      if (screens === 0) void native?.hide(false);
    };
  }, []);
}
