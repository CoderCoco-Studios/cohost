import { useEffect, useRef } from "react";
import { topModal } from "../components/Dialog";

export interface ShortcutActions {
  /** `/`: open the Mouth lab and focus its line field. */
  say(): void;
  /** `1` to `4`: open the view at that position. */
  view(index: number): void;
  mute(): void;
  help(): void;
  /** `Esc` with no dialog open: on the Body page, go up one level as the lab's Back control does (DASH-BODY-010). */
  up(): void;
}

const EDITABLE = "input, textarea, select, [contenteditable=''], [contenteditable='true']";

/**
 * Global keyboard shortcuts (DASH-SHELL-NAV-003): `/`, `1`-`4`, `m`, `Esc`, `?`. They do nothing while focus is in an input,
 * textarea, select or editable element, with Ctrl, Alt or Meta held, or (except `Esc`, and `m` over a dialog marked
 * `data-mute-shortcut`) while a modal dialog is open.
 * Esc closes the top-most modal dialog (the one opened last, which the browser also treats as the one Esc is for) by sending
 * it the `cancel` event itself and cancelling the key's default. A browser acts on Esc only when the keydown is not default-
 * prevented, so it does not also cancel the dialog (or the one behind it); the emulated DOM has no native Esc at all.
 */
// @spec DASH-SHELL-NAV-003, DASH-HOST-UI-069, DASH-BODY-010
export function useShortcuts(actions: ShortcutActions): void {
  const ref = useRef(actions);
  ref.current = actions;
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.ctrlKey || e.altKey || e.metaKey || e.defaultPrevented) return;
      const target = e.target as Element | null;
      const dialog = topModal();
      if (e.key === "Escape") {
        if (dialog) { e.preventDefault(); dialog.dispatchEvent(new Event("cancel", { cancelable: true })); }
        else if (!target?.closest?.(EDITABLE)) ref.current.up();
        return;
      }
      if (target?.closest?.(EDITABLE) || (target as HTMLElement | null)?.isContentEditable) return;
      const a = ref.current;
      // A dialog that keeps mute in reach (the launch progress dialog, DASH-HOST-UI-069) lets `m` through; nothing else.
      if (dialog) { if (e.key === "m" && dialog.hasAttribute("data-mute-shortcut")) a.mute(); return; }
      if (e.key === "/") { e.preventDefault(); a.say(); }
      else if (e.key >= "1" && e.key <= "4") a.view(Number(e.key) - 1);
      else if (e.key === "m") a.mute();
      else if (e.key === "?") a.help();
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, []);
}
