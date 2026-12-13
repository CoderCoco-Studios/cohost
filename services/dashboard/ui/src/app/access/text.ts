import type { TokenKind } from "../../state/types";

export const ENV_NAME: Record<TokenKind, string> = { control: "CONTROL_TOKEN" };
export const TOKEN_LABEL: Record<TokenKind, string> = { control: "Control token" };
/** What the token unlocks, in words (DASH-SHELL-ACC-003, DASH-SHELL-ACC-008). */
export const UNLOCKS: Record<TokenKind, string> = {
  control: "Needed to mute, say lines, save settings, send test inputs, control services, and read and edit viewer notes.",
};
/** The shortest control token the store takes (settings-store STORE-TOK-001). */
export const TOKEN_MIN = 32;
/** Where a lost token is replaced (DASH-SHELL-ACC-005, DASH-SHELL-ACC-014). */
export const LOST_TOKEN = "A lost token is replaced in the cohost app's window, which needs none: open Access there and choose \"Set a new control token\".";
