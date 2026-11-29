# Arrow: dashboard/settings

The settings routes (the config editor, the secret write, the pick lists), the Settings screen, the Tools settings and the confirmation of a tool call. A leaf of the [dashboard](../../intent/dashboard/dashboard-design.md) sub-HLD.

## Status

**MAPPED.** 83 specs: 83 implemented, 0 gaps, 0 deferred. The secret route writes the settings store's encrypted credentials and offers restarts by the manifest's `secrets` lists (DASH-SET-SECRET-001, -002, -008, -009, -012, -013). The Settings screen repeats the egress note beside the engine keys (DASH-SET-034), and the `stack` section has its page line (DASH-SET-035, MOD-CFG-001). `GET /options/voices` is a Kokoro list only (DASH-SET-OPT-001, -005). Tool events reach the loopback full surface as Tool rows (DASH-SET-FEED-011, -012).

Orientation:

- Design: [settings-design.md](../../intent/dashboard/settings/settings-design.md); the shared process, listener and gate model is the sub-HLD's.
- Cross-segment edges: The settings editor's routes are module-contract's (MOD-CFG-*); the presentation metadata and `SECRET_PATHS` are config's (CFG-PRES-*, CFG-SEC-*); the write is settings-store's (STORE-SET-*); the tool events and the confirmation are tools' (TOOL-*).

## References

### HLD
- docs/high-level-design.md (Segments table, operator: dashboard)

### LLD
- docs/intent/dashboard/dashboard-design.md (sub-HLD)
- docs/intent/dashboard/settings/settings-design.md

### EARS
- docs/intent/dashboard/settings/settings-specs.md (83 specs, prefix `DASH-SET`: 83 `[x]`, 0 `[ ]`, 0 `[D]`)

### Tests
`@spec DASH-SET-` annotations are in:
- services/dashboard/test/options.test.ts
- services/dashboard/test/secrets.test.ts
- services/dashboard/test/settings.test.ts
- services/dashboard/test/tools-feed.test.ts
- services/dashboard/test/tools-secrets.test.ts
- services/dashboard/test/tools.test.ts
- services/dashboard/test/ui/api.test.tsx
- services/dashboard/test/ui/components-form.test.tsx
- services/dashboard/test/ui/egress-note.test.tsx
- services/dashboard/test/ui/personality.test.tsx
- services/dashboard/test/ui/pickers.test.tsx
- services/dashboard/test/ui/settings-avatar.test.tsx
- services/dashboard/test/ui/settings-model.test.tsx
- services/dashboard/test/ui/settings-page.test.tsx
- services/dashboard/test/ui/settings-real.test.tsx
- services/dashboard/test/ui/settings-save-outcomes.test.tsx
- services/dashboard/test/ui/settings-secrets.test.tsx
- services/dashboard/test/ui/settings-unset.test.tsx
- services/dashboard/test/ui/stylesheet.test.tsx
- services/dashboard/test/ui/tools-confirm.test.tsx
- services/dashboard/test/ui/tools-feed-rows.test.tsx
- services/dashboard/test/ui/tools-settings.test.tsx
- services/dashboard/test/ui/visual-defects.test.tsx
- services/dashboard/test/unlock.test.ts

### Code
`@spec DASH-SET-` annotations are in:
- services/dashboard/src/feed.ts
- services/dashboard/src/host.ts
- services/dashboard/src/options.ts
- services/dashboard/src/routes.ts
- services/dashboard/src/secrets.ts
- services/dashboard/src/tools-routes.ts
- services/dashboard/ui/src/app/ConfirmBars.tsx
- services/dashboard/ui/src/components/ModelPicker.tsx
- services/dashboard/ui/src/components/SecretField.tsx
- services/dashboard/ui/src/components/Select.tsx
- services/dashboard/ui/src/components/Slider.tsx
- services/dashboard/ui/src/components/Switch.tsx
- services/dashboard/ui/src/components/VoicePicker.tsx
- services/dashboard/ui/src/screens/body/feedRows.ts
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
| Pick lists | DASH-SET-OPT-001 to DASH-SET-OPT-005 | 5 | 0 | 0 |
| Settings screen | DASH-SET-001 to DASH-SET-035 | 35 | 0 | 0 |
| Tools settings and confirmation (TOOL) | DASH-SET-TOOL-001 to DASH-SET-TOOL-026, DASH-SET-FEED-011 to DASH-SET-FEED-012 | 28 | 0 | 0 |

**Summary:** 83 specs: 83 implemented, 0 deferred, 0 gaps.

## Coverage notes

DASH-SET-SECRET-004 is retired; no number is reused.
