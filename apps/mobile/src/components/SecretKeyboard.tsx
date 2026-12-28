import { requireNativeView, requireOptionalNativeModule } from "expo";
import { Fragment, type PropsWithChildren } from "react";

/**
 * Android only: the keyboard hears that the field inside shows a password and
 * that it may learn nothing from it. React Native's own `visible-password`
 * leaves out that the field holds text, so a keyboard may not know the kind.
 */
export const SecretKeyboard =
  requireOptionalNativeModule("WhitespacePhraseKeyboard") === null
    ? Fragment
    : requireNativeView<PropsWithChildren>("WhitespacePhraseKeyboard");
