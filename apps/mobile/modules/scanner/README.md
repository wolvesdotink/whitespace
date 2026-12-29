# The camera that looks for a code

A view that shows what the camera of a phone sees and hands one picture at a time to JavaScript. The page that signs in a new device looks for a QR code in it (identity protocol section 22), with `readCode` of the client core. The web build has the same view over `getUserMedia` (`src/approval/ScannerView.tsx`).

```tsx
const Scanner = requireNativeView("WhitespaceScanner");

<Scanner ref={view} onEnd={() => …} style={…} />
const picture = await view.current.frame(); // { luma, width, height }, or null
```

- **The camera runs as long as the view is on the screen.** Mount it once the person allowed the camera, and take it away as soon as the code is found, the page is left or the app goes to the background. The view asks for no permission.
- **`frame()` waits for the next picture.** `luma` has one byte of brightness for each pixel, row by row, `width * height` of them, at most 1280 × 960. The pixels lie as the camera takes them, so on an upright phone the picture is on its side. `readCode` does not mind.
- **One picture is under way at a time.** A second call gives the first one `null`, and so does the end of the view. A camera that nobody asks throws its pictures away.
- **`onEnd`** says that there is no camera, or that it stopped, for example because another app took it.
- **Pictures stay in memory.** No file, no log, no other use.

## What nobody has seen yet

The Android part compiles in CI. The Swift part has not been compiled yet, and an iPhone or its simulator never ran it. A simulator of an iPhone has no camera, and the picture of Android's emulator is a drawn room, so on a real phone somebody has to look by hand:

- that the camera finds the code on the screen of a computer and of another phone, also a dimmed one, and how far away;
- that the picture stands upright and is not stretched, also on a tablet that is turned, on both systems;
- that the light of the camera goes off after the code, after "Back", and when the app goes to the background, and that the picture comes back with the app;
- what shows while another app holds the camera, and after a phone call;
- that a refusal, also one taken back in the settings, leads where the page says.

## Decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who takes the pictures | A module of our own | `expo-camera`: on Android it brings Google's ML Kit, which sends Google figures about its use |
| Who reads the code | The client core, from the brightness alone | The system's reader on an iPhone: the two phones would then take different codes, and the picture is there anyway |
| How pictures come | JavaScript asks for the next one | An event for each: a slow phone would queue pictures of several megabytes |
| The camera of Android | `android.hardware.camera2`, which every phone has | CameraX: a library of Google more, for one stream that needs none of it |
| What it can do | Nothing but this | Light, zoom, a choice of cameras and other codes: nobody needs them for a code on a screen in front of them |
