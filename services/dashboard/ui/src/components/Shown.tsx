import { useRef, useState, type RefObject } from "react";
import { Button } from "./Button";

/** Copies a field's value, or selects it where the clipboard cannot be written, and says which. */
async function copyFrom(input: RefObject<HTMLInputElement | null>, value: string): Promise<string> {
  try {
    if (navigator.clipboard?.writeText) { await navigator.clipboard.writeText(value); return "Copied."; }
  } catch { /* fall through to selecting the text */ }
  input.current?.focus();
  input.current?.select();
  return "Selected. Press Ctrl+C to copy it by hand.";
}

/**
 * A secret shown in a read-only field with Copy and, where `onHide` is given, Hide. Its value lives in the caller's state alone:
 * it is never written to storage, the address bar or the console (DASH-HOST-SETUP-008, DASH-SET-STORE-009).
 */
export function Shown({ label, value, onHide }: { label: string; value: string; onHide?: () => void }) {
  const input = useRef<HTMLInputElement>(null);
  const [note, setNote] = useState("");
  return (
    <div className="copy-command">
      <input ref={input} className="field mono" type="text" readOnly aria-label={label} value={value} autoComplete="off" spellCheck={false} onFocus={(e) => e.target.select()} />
      <Button size="sm" onClick={() => void copyFrom(input, value).then(setNote)}>Copy</Button>
      {onHide ? <Button size="sm" onClick={onHide}>Hide</Button> : null}
      <span className="help" role="status">{note}</span>
    </div>
  );
}
