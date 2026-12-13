import { createStore } from "./store";

/**
 * What the recovery-key banner and the Store screen tell each other (DASH-HOST-RCV-029, DASH-SET-STORE-009): that the owner asked
 * to see the key, which the Store screen's Recovery key part answers by requesting it, and that the key was confirmed as saved,
 * which hides the banner. It holds no key: the key lives in the Store screen's own state while it is shown.
 */
export const recoveryKeySignals = createStore<{ show: number; confirmed: number }>({ show: 0, confirmed: 0 });

/** The owner pressed "Show the recovery key": the Store screen shows it once it is open. */
export const askForRecoveryKey = (): void => recoveryKeySignals.set((s) => ({ ...s, show: s.show + 1 }));
/** The key was confirmed as saved, on whichever of the two the owner pressed it. */
export const recoveryKeyConfirmed = (): void => recoveryKeySignals.set((s) => ({ ...s, confirmed: s.confirmed + 1 }));
