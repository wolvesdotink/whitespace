declare global {
  interface Navigator {
    /** Chromium's alone. `saveData`: the person asked the browser to spare data. */
    readonly connection?: { readonly saveData?: boolean };
  }
}

/** Whether the person told this browser to spare data. */
export const systemSavesData = (): boolean => navigator.connection?.saveData === true;
