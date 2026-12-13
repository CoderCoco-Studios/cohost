# Arrow: dashboard/settings

The settings routes (the config editor, the secret write, the emotion map, the pick lists), the Settings screen, the Tools settings and the confirmation of a tool call. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 109 specs: 108 implemented, 1 gap, 0 deferred. Open: the `stack` section's line names only the app's own actions (DASH-SET-035). The `desktop_audio` section's page says when each of its keys applies in place of its readers (DASH-SET-043; `SectionPage.tsx`). The personality editor reads the personality again after a Reflect applied its block, or keeps unsaved text and offers Reload (DASH-SET-041; `Personality.tsx`, the tracking in `store.ts`). The Store screen and its routes are built for the one operator surface ([decision](../../decisions/one-operator-surface.md)): `GET /store` and the `/store/*` routes in `store_routes.rs` (the check, backups and restore, export, import with its dry-run plan and etag, the recovery key and the master key's rotation for the owner session, deleting the credentials, and the ears listener key), their 503 in setup mode and config recovery mode, and the Store page of the System group, `StorePage.tsx` (DASH-SET-STORE-001 to -013). A restore and an import reopen the server's one store, end every session, and, when the replaced store holds no token verifier or fails its check, ask for the start to run again once answered (DASH-SET-STORE-003, -005; dashboard-server DSRV-START-024). "Reset to default" beside a saved key that is no secret marks it reset in the unsaved edit, and the save sends the key in `remove` (DASH-SET-042; `SectionPage.tsx`, `store.ts`). The emotion map, the store's `expressions` document, is read and written whole through `GET` and `PUT /avatar/expressions`, validated by `ExpressionMapSchema` against the store's revision as the etag, with the projections of its units rewritten after a save (DASH-SET-EXP-001 to -005, settings-store STORE-PROJ-007), and edited on the Avatar page's Emotion map card (DASH-SET-036 to -040). The secret route writes the settings store's encrypted credentials and offers restarts by the manifest's `secrets` lists (DASH-SET-SECRET-001, -002, -008, -009, -012, -013). The Settings screen repeats the egress note beside the engine keys (DASH-SET-034), and the `stack` section has its page line (DASH-SET-035, MOD-CFG-001). `GET /options/voices` is a Kokoro list only (DASH-SET-OPT-001, -005). Tool events reach the loopback full surface as Tool rows (DASH-SET-FEED-011, -012).

Orientation:

- Design: [settings-design.md](../../intent/dashboard/settings/settings-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: The settings editor's routes are module-contract's (MOD-CFG-*); the presentation metadata and `SECRET_PATHS` are config's (CFG-PRES-*, CFG-SEC-*); the write and the emotion map's projections are settings-store's (STORE-SET-*, STORE-PROJ-007); `ExpressionMapSchema` is config's (CFG-SCH-007, CFG-SCH-101); the tool events and the confirmation are tools' (TOOL-*).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/settings/settings-design.md

### EARS
- docs/intent/dashboard/settings/settings-specs.md (109 specs, prefix `DASH-SET`: 108 `[x]`, 1 `[ ]`, 0 `[D]`)

### Tests
`@spec DASH-SET-` annotations are in:
- crates/cohost-dashboard/tests/secrets.rs
- crates/cohost-dashboard/tests/setup.rs
- crates/cohost-dashboard/tests/start.rs
- crates/cohost-dashboard/tests/store_screen.rs
- services/dashboard/test/conformance/secrets.test.ts
- services/dashboard/test/ui/api.test.tsx
- services/dashboard/test/ui/components-form.test.tsx
- services/dashboard/test/ui/egress-note.test.tsx
- services/dashboard/test/ui/body-labs.test.tsx
- services/dashboard/test/ui/personality.test.tsx
- services/dashboard/test/ui/pickers.test.tsx
- services/dashboard/test/ui/settings-avatar.test.tsx
- services/dashboard/test/ui/settings-expressions.test.tsx
- services/dashboard/test/ui/settings-model.test.tsx
- services/dashboard/test/ui/settings-page.test.tsx
- services/dashboard/test/ui/settings-real.test.tsx
- services/dashboard/test/ui/settings-save-outcomes.test.tsx
- services/dashboard/test/ui/settings-secrets.test.tsx
- services/dashboard/test/ui/settings-store-page.test.tsx
- services/dashboard/test/ui/settings-unset.test.tsx
- services/dashboard/test/ui/stylesheet.test.tsx
- services/dashboard/test/ui/tools-confirm.test.tsx
- services/dashboard/test/ui/tools-feed-rows.test.tsx
- services/dashboard/test/ui/tools-settings.test.tsx
- services/dashboard/test/ui/visual-defects.test.tsx

### Code
`@spec DASH-SET-` annotations are in:
- crates/cohost-dashboard/src/settings.rs
- crates/cohost-dashboard/src/store_routes.rs
- crates/cohost-dashboard/src/recovery.rs
- crates/cohost-dashboard/src/setup.rs
- crates/cohost-dashboard/src/feed/mod.rs
- crates/cohost-dashboard/src/listeners.rs
- crates/cohost-dashboard/src/upstream.rs
- crates/cohost-dashboard/src/routes.rs
- crates/cohost-dashboard/src/secrets.rs
- crates/cohost-dashboard/src/secrets.rs
- crates/cohost-dashboard/src/writes.rs
- services/dashboard/ui/src/app/ConfirmBars.tsx
- services/dashboard/ui/src/components/ModelPicker.tsx
- services/dashboard/ui/src/components/SecretField.tsx
- services/dashboard/ui/src/components/Select.tsx
- services/dashboard/ui/src/components/Slider.tsx
- services/dashboard/ui/src/components/Switch.tsx
- services/dashboard/ui/src/components/VoicePicker.tsx
- services/dashboard/ui/src/screens/body/feedRows.ts
- services/dashboard/ui/src/screens/settings/EmotionMap.tsx
- services/dashboard/ui/src/screens/settings/Personality.tsx
- services/dashboard/ui/src/screens/settings/RestartBanner.tsx
- services/dashboard/ui/src/screens/settings/SaveBar.tsx
- services/dashboard/ui/src/screens/settings/SectionNav.tsx
- services/dashboard/ui/src/screens/settings/SectionPage.tsx
- services/dashboard/ui/src/screens/settings/SensitiveNote.tsx
- services/dashboard/ui/src/screens/settings/ToolSettings.tsx
- services/dashboard/ui/src/screens/settings/index.tsx
- services/dashboard/ui/src/screens/settings/picklists.ts
- services/dashboard/ui/src/screens/settings/schemaModel.ts
- services/dashboard/ui/src/screens/settings/secrets.tsx
- services/dashboard/ui/src/screens/settings/store.ts
- services/dashboard/ui/src/state/egress.ts
- services/dashboard/ui/src/state/feed.ts
- services/dashboard/ui/src/state/tools.ts

## Spec Coverage

| Category | Spec IDs | Implemented | Deferred | Gaps |
|----------|----------|-------------|----------|------|
| Secret write | DASH-SET-SECRET-001 to DASH-SET-SECRET-015 | 15 | 0 | 0 |
| Emotion map (EXP) | DASH-SET-EXP-001 to DASH-SET-EXP-005 | 5 | 0 | 0 |
| Pick lists | DASH-SET-OPT-001 to DASH-SET-OPT-005 | 5 | 0 | 0 |
| Settings screen | DASH-SET-001 to DASH-SET-043 | 42 | 0 | 1 |
| Tools settings and confirmation (TOOL) | DASH-SET-TOOL-001 to DASH-SET-TOOL-026, DASH-SET-FEED-011 to DASH-SET-FEED-012 | 28 | 0 | 0 |
| The Store screen (STORE) | DASH-SET-STORE-001 to DASH-SET-STORE-013 | 13 | 0 | 0 |

**Summary:** 109 specs: 108 implemented, 0 deferred, 1 gap.

## Coverage notes

DASH-SET-SECRET-004 is retired; no number is reused.
