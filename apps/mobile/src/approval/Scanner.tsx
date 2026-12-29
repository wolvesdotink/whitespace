import type { MessageId } from "@whitespace/i18n";
import { Notice, PillButton, Text } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { Platform, View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { useAppShows } from "../components/useAppShows";
import type { Codes } from "./approval";
import type { Frame, NoCamera } from "./frames";
import { askForCamera, cameraAsks, ScannerView } from "./ScannerView";

type State = "asking" | "why" | "on" | NoCamera;

const REFUSED = Platform.OS === "web" ? "scan.refusedBrowser" : "scan.refusedPhone";

/**
 * Looks for a code with the camera: first why it asks for the permission,
 * then what the camera sees. `onCode` gets the text of the first one. The
 * camera is off once it found one, the person leaves, or the app or the tab
 * does not show. Without a camera it says so, and the page has the other way.
 */
export function Scanner({ codes, onCode }: { codes: Codes; onCode: (text: string) => void }) {
  const intl = useIntl();
  const say = (id: MessageId) => intl.formatMessage({ id });
  const [state, setState] = useState<State>("asking");
  const notice = useRef<FocusTarget>(null);
  const here = useRef(true);
  const shows = useAppShows();
  const focused = useIsFocused();
  useEffect(() => {
    here.current = true;
    void cameraAsks().then((asks) => here.current && setState(asks ? "why" : "on"));
    return () => {
      here.current = false;
    };
  }, []);
  useEffect(() => {
    if (state === "refused" || state === "none") focus(notice.current);
  }, [state]);
  const open = async () => {
    setState("asking");
    const allowed = await askForCamera();
    if (here.current) setState(allowed ? "on" : "refused");
  };
  const read = ({ luma, width, height }: Frame) => {
    const text = codes.readCode(luma, width, height);
    if (text !== null) onCode(text);
    return text !== null;
  };
  switch (state) {
    case "asking":
      return null;
    case "why":
      return (
        <>
          <Text>{say(Platform.OS === "web" ? "scan.whyBrowser" : "scan.whyPhone")}</Text>
          <PillButton label={say("camera.open")} onPress={() => void open()} />
        </>
      );
    case "on":
      return (
        shows && focused && <ScannerView read={read} onEnd={setState} label={say("camera.sees")} />
      );
    case "refused":
    case "none":
      return (
        <View ref={notice} tabIndex={-1}>
          <Notice
            text={say(state === "refused" ? REFUSED : "scan.none")}
            action={{ label: say("common.tryAgain"), onPress: () => void open() }}
          />
        </View>
      );
  }
}
