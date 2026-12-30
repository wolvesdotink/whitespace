// The camera of a phone, for the code of an approval: `modules/scanner`. It is
// on while the view is on the screen, and hands over one picture at a time.

import { useTheme } from "@whitespace/ui";
import { requireNativeView } from "expo";
import { getCameraPermissionsAsync, requestCameraPermissionsAsync } from "expo-image-picker";
import { type Ref, useEffect, useRef } from "react";
import type { ViewProps } from "react-native";
import { useLatest } from "../page/LikeControl";
import { type Frame, lookAt, type ScannerViewProps } from "./frames";

type Native = { frame(): Promise<Frame | null> };

const NativeScanner = requireNativeView<ViewProps & { ref: Ref<Native>; onEnd: () => void }>(
  "WhitespaceScanner",
);

/** Whether somebody may be asked for the permission, so that the page says first what it is for. */
export const cameraAsks = async (): Promise<boolean> =>
  !(await getCameraPermissionsAsync()).granted;

/** Asks for the permission. */
export const askForCamera = async (): Promise<boolean> =>
  (await requestCameraPermissionsAsync()).granted;

export function ScannerView({ read, onEnd, label }: ScannerViewProps) {
  const theme = useTheme();
  const view = useRef<Native>(null);
  const reads = useLatest(read);
  useEffect(() => {
    const stop = new AbortController();
    // A view that goes away answers no call, and then nobody waits for it.
    void lookAt(
      async () => (await view.current?.frame()) ?? null,
      (frame) => reads.current(frame),
      stop.signal,
    ).catch(() => {});
    return () => stop.abort();
  }, [reads]);
  return (
    <NativeScanner
      ref={view}
      onEnd={() => onEnd("none")}
      testID="viewfinder"
      accessible
      accessibilityLabel={label}
      style={{
        width: "100%",
        aspectRatio: 1,
        overflow: "hidden",
        borderRadius: theme.radius.panel,
        backgroundColor: theme.colors.launch,
      }}
    />
  );
}
