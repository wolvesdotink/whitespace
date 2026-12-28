import type { MessageId } from "@whitespace/i18n";
import { Notice, PillButton, Text, useTheme, webElement } from "@whitespace/ui";
import { useIsFocused } from "expo-router";
import { type Ref, useEffect, useRef, useState } from "react";
import { useIntl } from "react-intl";
import { View } from "react-native";
import { type FocusTarget, focus } from "../components/focus";
import { useAppShows } from "../components/useAppShows";
import { useLatest } from "../page/LikeControl";
import { usePhotoMaxHeight } from "../page/PostImages";
import type { Camera, CameraUse, Facing, Shot, Viewfinder } from "./camera";
import type { PickedPhoto } from "./prepare";

type State = "closed" | "why" | "starting" | "refused" | "none" | Viewfinder;

/**
 * "Take a photo", and under it what the camera needs: why it asks for the
 * permission, before the browser or the phone does, and in a browser what
 * the camera sees, with the button that takes the photo. Nothing is taken
 * before that press. Without the permission or a camera it says so, and the
 * choice of files beside it stays. In a browser the camera is off once the
 * photo is taken, the person closes it, the screen no longer shows, or the
 * post is full.
 */
export function CameraStep({
  camera,
  use,
  disabled,
  onPhoto,
  buttonRef,
}: {
  camera: Camera;
  /** What the photo is for, or `null` for one that nothing takes up again after the system ended the app. */
  use: CameraUse | null;
  disabled: boolean;
  onPhoto: (photo: PickedPhoto) => void;
  buttonRef: Ref<FocusTarget>;
}) {
  const intl = useIntl();
  const theme = useTheme();
  const maxHeight = usePhotoMaxHeight();
  const [state, setState] = useState<State>("closed");
  const button = useRef<FocusTarget>(null);
  const first = useRef<FocusTarget>(null);
  const place = useRef<FocusTarget>(null);
  const photoTo = useLatest(onPhoto);
  const finder = typeof state === "object" ? state : null;
  // Which opening is the last one: an answer to another comes too late.
  const run = useRef(0);
  const stopped = useRef(false);
  const label = intl.formatMessage({ id: "camera.sees" });

  useEffect(() => {
    if (finder === null) return;
    const room = webElement(place.current);
    if (room !== null) finder.show(room, label);
    finder.onEnd(() => setState("none"));
    return finder.stop;
  }, [finder, label]);

  const shows = useAppShows();
  const focused = useIsFocused();
  const away = !shows || !focused || disabled;
  useEffect(() => {
    if (away && finder !== null) setState("closed");
  }, [away, finder]);
  useEffect(() => {
    stopped.current = false;
    return () => {
      stopped.current = true;
    };
  }, []);

  // Focus follows the person into what opened, and back to the button.
  const before = useRef(state);
  useEffect(() => {
    if (before.current === state) return;
    before.current = state;
    if (away || state === "starting") return;
    focus(state === "closed" ? button.current : first.current);
  }, [state, away]);

  useEffect(() => {
    if (use === null) return;
    void camera.left(use).then((photo) => {
      if (photo !== null) photoTo.current(photo);
    });
  }, [camera, use, photoTo]);

  const taken = (shot: Shot) => {
    switch (shot.kind) {
      case "photo":
        setState("closed");
        return photoTo.current(shot.photo);
      case "viewfinder":
        return setState(shot.finder);
      default:
        return setState(shot.kind);
    }
  };
  const open = async (facing?: Facing) => {
    run.current += 1;
    const mine = run.current;
    // Many phones run one camera at a time.
    finder?.stop();
    setState("starting");
    const shot = await camera.open(use, facing);
    // A photo counts also once a chosen file took the place of this button.
    if (mine === run.current && (!stopped.current || shot.kind === "photo")) return taken(shot);
    if (shot.kind === "viewfinder") shot.finder.stop();
    if (shot.kind === "photo") shot.photo.blob.release?.();
  };
  const press = async () => {
    if (state !== "closed" && state !== "refused" && state !== "none") return;
    if (await camera.asks()) setState("why");
    else await open();
  };
  const shoot = async (from: Viewfinder) => {
    const photo = await from.shoot();
    if (photo === null) return setState("none");
    setState("closed");
    photoTo.current(photo);
  };
  const close = () => {
    run.current += 1;
    setState("closed");
  };

  const say = (id: MessageId) => <Text>{intl.formatMessage({ id })}</Text>;
  const act = (id: MessageId, onPress: () => void, isFirst = false) => (
    <PillButton
      {...(isFirst && { ref: first, variant: "primary" as const })}
      label={intl.formatMessage({ id })}
      onPress={onPress}
    />
  );
  const row = { flexDirection: "row", flexWrap: "wrap", gap: theme.space.sm } as const;
  return (
    <>
      <PillButton
        ref={(view) => {
          button.current = view;
          if (typeof buttonRef === "function") buttonRef(view);
          else if (buttonRef !== null) buttonRef.current = view;
        }}
        testID="take-photo"
        label={intl.formatMessage({ id: "camera.take" })}
        disabled={disabled}
        onPress={() => void press()}
      />
      {state !== "closed" && !disabled && (
        <View testID="camera" style={{ width: "100%", gap: theme.space.sm }}>
          {state === "why" && (
            <>
              {say(camera.isSystem ? "camera.whyPhone" : "camera.whyBrowser")}
              <View style={row}>
                {act("camera.open", () => void open(), true)}
                {act("common.cancel", close)}
              </View>
            </>
          )}
          {state === "starting" && (
            <>
              <Text tone="muted" aria-live="polite">
                {intl.formatMessage({ id: "camera.starting" })}
              </Text>
              <View style={row}>{act("common.cancel", close)}</View>
            </>
          )}
          {finder !== null && (
            <>
              <View
                ref={place}
                testID="viewfinder"
                style={{
                  maxHeight,
                  overflow: "hidden",
                  borderRadius: theme.radius.panel,
                  backgroundColor: theme.colors.frame,
                }}
              />
              <View style={row}>
                {act("camera.shoot", () => void shoot(finder), true)}
                {finder.other !== null &&
                  act("camera.turn", () => void open(finder.other ?? undefined))}
                {act("camera.close", close)}
              </View>
            </>
          )}
          {(state === "refused" || state === "none") && (
            <View ref={first} tabIndex={-1}>
              <Notice
                testID="camera-refused"
                text={intl.formatMessage({
                  id:
                    state === "none"
                      ? "camera.none"
                      : camera.isSystem
                        ? "camera.refusedPhone"
                        : "camera.refusedBrowser",
                })}
              />
            </View>
          )}
        </View>
      )}
    </>
  );
}
