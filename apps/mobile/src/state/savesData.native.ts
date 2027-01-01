import { requireOptionalNativeModule } from "expo";

/** Whether the person told this phone to spare data: Low Data Mode on iOS, Data Saver on Android. */
export const systemSavesData = (): boolean =>
  requireOptionalNativeModule<{ isOn(): boolean }>("WhitespaceDataSaver")?.isOn() === true;
