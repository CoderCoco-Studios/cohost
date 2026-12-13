# Arrow: dashboard/shell

The operator shell of the dashboard UI: the app's shape, the Aurora theme, header, routing, shortcuts and dialogs, the Services screen, the Access dialog, the unlock link, and layout, accessibility and UI tests. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 79 specs: 56 implemented (one a retired number, DASH-SHELL-UNL-007), 18 gaps, 5 deferred. The gaps are the one-operator-surface pass ([decision](../../decisions/one-operator-surface.md)): the owner session and the app link (DASH-SHELL-OWN-001 to -006), replacing the control token from the Access panel (DASH-SHELL-ACC-013 to -016), the link an unlocked page shows for another browser with its expiry (DASH-SHELL-UNL-006, DASH-SHELL-UNL-014), the forget route expiring the owner cookie (DASH-SHELL-UNL-008), and the Access dialog and the invalid-link page naming the app in place of a task (DASH-SHELL-ACC-003, -005, -010, DASH-SHELL-UNL-004); DASH-SHELL-UNL-001 names the exception for a server whose caller withholds the line. The unlock line is written once at start (the app prints it when it has no window, DESK-HEAD-008); the pinned and redrawn line (DASH-SHELL-UNL-009 to -013) is deferred (dashboard-server DSRV-DEF-001). The Access dialog names the start flags (DASH-SHELL-ACC-010). The terminal theme tokens of both themes are defined (DASH-SHELL-THEME-001, -007 to -009).

Orientation:

- Design: [shell-design.md](../../intent/dashboard/shell/shell-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: The service states come from control-plane's tracker; the manifest's pause and test descriptors are module-contract's (MOD-PAUSE-*, MOD-TEST-*); the session key behind the unlock cookie is settings-store's; docs-site keeps the `#the-states` anchor the Services screen links (DOCS-LIVE-012).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/shell/shell-design.md

### EARS
- docs/intent/dashboard/shell/shell-specs.md (79 specs, prefix `DASH-SHELL`: 56 `[x]`, 18 `[ ]`, 5 `[D]`)

### Tests
`@spec DASH-SHELL-` annotations are in:
- services/dashboard/test/docs-script.test.ts
- services/dashboard/test/ui/access-dialog.test.tsx
- services/dashboard/test/ui/access.test.tsx
- services/dashboard/test/ui/api.test.tsx
- services/dashboard/test/ui/body-feed.test.tsx
- services/dashboard/test/ui/body-page.test.tsx
- services/dashboard/test/ui/body-tokens.test.tsx
- services/dashboard/test/ui/build-log.test.tsx
- services/dashboard/test/ui/build.test.tsx
- services/dashboard/test/ui/components-display.test.tsx
- services/dashboard/test/ui/components-form.test.tsx
- services/dashboard/test/ui/dialog-strictmode.test.tsx
- services/dashboard/test/ui/dialog.test.tsx
- services/dashboard/test/ui/feed-card.test.tsx
- services/dashboard/test/ui/feed.test.tsx
- services/dashboard/test/ui/inject-form.test.tsx
- services/dashboard/test/ui/launch-modal.test.tsx
- services/dashboard/test/ui/mouth-avatar.test.tsx
- services/dashboard/test/ui/mouth-say.test.tsx
- services/dashboard/test/ui/personality.test.tsx
- services/dashboard/test/ui/routes.test.tsx
- services/dashboard/test/ui/services-off.test.tsx
- services/dashboard/test/ui/services-stack.test.tsx
- services/dashboard/test/ui/services-test-sheet.test.tsx
- services/dashboard/test/ui/services.test.tsx
- services/dashboard/test/ui/settings-page.test.tsx
- services/dashboard/test/ui/settings-real.test.tsx
- services/dashboard/test/ui/settings-secrets.test.tsx
- services/dashboard/test/ui/shell.test.tsx
- services/dashboard/test/ui/sink.test.tsx
- services/dashboard/test/ui/stylesheet.test.tsx
- services/dashboard/test/ui/theme.test.tsx
- services/dashboard/test/ui/tokens.test.tsx
- services/dashboard/test/ui/tools-confirm.test.tsx
- services/dashboard/test/ui/tools-feed-rows.test.tsx
- services/dashboard/test/ui/tools-test-sheet.test.tsx
- services/dashboard/test/ui/viewers.test.tsx
- services/dashboard/test/ui/visual-defects.test.tsx

### Code
`@spec DASH-SHELL-` annotations are in:
- crates/cohost-dashboard/src/access.rs
- crates/cohost-dashboard/src/args.rs
- crates/cohost-dashboard/src/main.rs
- crates/cohost-dashboard/src/opener.rs
- crates/cohost-dashboard/src/recovery.rs
- crates/cohost-dashboard/src/routes.rs
- crates/cohost-dashboard/src/start.rs
- services/dashboard/src/unlock-link.ts
- services/dashboard/ui/src/app/AccessDialog.tsx
- services/dashboard/ui/src/app/App.tsx
- services/dashboard/ui/src/app/Header.tsx
- services/dashboard/ui/src/app/access/CopyCommand.tsx
- services/dashboard/ui/src/app/access/TokenForm.tsx
- services/dashboard/ui/src/app/access/TokenPanel.tsx
- services/dashboard/ui/src/app/access/check.ts
- services/dashboard/ui/src/app/connection.tsx
- services/dashboard/ui/src/app/routes.ts
- services/dashboard/ui/src/app/shortcuts.ts
- services/dashboard/ui/src/components/ActionStatus.tsx
- services/dashboard/ui/src/components/Dialog.tsx
- services/dashboard/ui/src/components/Field.tsx
- services/dashboard/ui/src/components/Slider.tsx
- services/dashboard/ui/src/components/Status.tsx
- services/dashboard/ui/src/screens/body/Feed.tsx
- services/dashboard/ui/src/screens/body/Figure.tsx
- services/dashboard/ui/src/screens/body/feedRows.ts
- services/dashboard/ui/src/screens/body/index.tsx
- services/dashboard/ui/src/screens/body/labs/AvatarSection.tsx
- services/dashboard/ui/src/screens/body/labs/InjectForm.tsx
- services/dashboard/ui/src/screens/body/labs/SayLine.tsx
- services/dashboard/ui/src/screens/body/labs/WipeContext.tsx
- services/dashboard/ui/src/screens/services/ServiceRow.tsx
- services/dashboard/ui/src/screens/services/TestSheet.tsx
- services/dashboard/ui/src/screens/services/index.tsx
- services/dashboard/ui/src/screens/services/model.ts
- services/dashboard/ui/src/screens/settings/Personality.tsx
- services/dashboard/ui/src/screens/settings/SaveBar.tsx
- services/dashboard/ui/src/screens/settings/index.tsx
- services/dashboard/ui/src/screens/viewers/index.tsx
- services/dashboard/ui/src/state/access.ts
- services/dashboard/ui/src/state/api.ts
- services/dashboard/ui/src/state/build-log.ts
- services/dashboard/ui/src/state/feed.ts
- services/dashboard/ui/src/state/hooks.ts
- services/dashboard/ui/src/state/theme.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Web page | DASH-SHELL-UI-001 to DASH-SHELL-UI-033 (20 IDs) | 20 | 0 | 0 |
| Access dialog | DASH-SHELL-ACC-001 to DASH-SHELL-ACC-012 | 9 | 0 | 3 |
| Unlock link (UNL) | DASH-SHELL-UNL-001 to DASH-SHELL-UNL-014 | 4 | 5 | 5 |
| Owner session (OWN) | DASH-SHELL-OWN-001 to DASH-SHELL-OWN-006 | 0 | 0 | 6 |
| Replacing the control token | DASH-SHELL-ACC-013 to DASH-SHELL-ACC-016 | 0 | 0 | 4 |
| Navigation and shortcuts | DASH-SHELL-NAV-001 to DASH-SHELL-NAV-004 | 4 | 0 | 0 |
| Theme | DASH-SHELL-THEME-001 to DASH-SHELL-THEME-011 | 11 | 0 | 0 |
| Accessibility and layout | DASH-SHELL-A11Y-001 to DASH-SHELL-A11Y-008 | 8 | 0 | 0 |

**Summary:** 79 specs: 56 implemented, 5 deferred, 18 gaps.

## Coverage notes

DASH-SHELL-UI-016, DASH-SHELL-UI-029 and DASH-SHELL-ACC-009 are retired; no number is reused. Manual checks for what an emulated DOM cannot cover (320 px layout, keyboard and screen-reader passes, colour and motion) are the design's Manual verification and the docs site's Single-PC checklist (`docs/advanced/testing/single-pc.md`).
