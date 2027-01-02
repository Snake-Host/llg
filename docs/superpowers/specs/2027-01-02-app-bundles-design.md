# Built-in application bundles

## Intent and why

Some games need several processes routed together. Escape from Tarkov, for example, needs its launcher, game, anticheat, WebView, and `powershell.exe` components on the same routed path or it crashes. Adding those rules one by one in **Add application...** is tedious and easy to get wrong.

The client should ship curated built-in bundles so the user can select a game once and add all of its components in one action, while keeping the existing freedom to add, remove, and manage individual custom applications.

## Goals

- Ship a built-in **Escape from Tarkov** bundle containing the six components from the user's settings file, including `powershell.exe`.
- Let the user pick a built-in bundle from the Applications tab and add all missing components in one action.
- Keep bundle components as ordinary flat application entries in `llg-settings.json`; no settings schema change.
- Skip rules that are already routed, and report how many components were added versus skipped.
- Keep the existing **Add application...** flow unchanged for custom applications.
- Show only bundles that apply to the current platform; the Tarkov bundle is Windows-only.
- Update tests and Windows/Linux user documentation.

## Non-goals

- No user-created or user-edited bundles.
- No grouped/collapsible bundle rows, bundle-level Remove, or stored bundle identity.
- No remote/network-fetched preset catalog.
- No automatic removal of components when a preset is deselected.
- No change to default settings, routing rules, traffic display, or update behavior.

## Anti-goals

- Do not add `powershell.exe` to routing unless the user explicitly adds the Tarkov preset or adds it manually.
- Do not overwrite or reorder existing rules when adding a preset.
- Do not leave a partially saved preset if validation or saving fails.
- Do not break existing settings files or custom application rules.

## Constraints

- Existing app rules use `RoutedApp { name, match_kind, value }` with `ProgramName` or `ExactPath`.
- Existing duplicate validation keys rules by `(match_kind, trimmed value)`.
- Application editing stays gated by the existing busy/running/config checks.
- Presets must work offline because they are compiled into the client.

## Approaches considered

1. **Embedded preset catalog with flat expansion (chosen).** Preset definitions live in a JSON asset compiled into LLG. Choosing a preset adds its missing components as normal app rules. This fits the existing settings schema, requires no migration, and keeps custom editing unchanged.
2. **User-defined/grouped bundles.** Store bundle membership and render groups with shared removal. More flexible, but requires schema and UI changes beyond what was asked.
3. **Remote preset manifest.** Fetch bundles from the runtime manifest host. Lets presets update without an LLG release, but adds network failure modes, compatibility checks, and trust/verification work unnecessary for a small curated list.

## Design

### Preset catalog

- Add `rust/assets/app-presets.json` with schema `1`, containing a `presets` array.
- A preset has a stable `id`, display `name`, optional `platforms` (`windows` / `linux`), and an `apps` array of normal `RoutedApp` entries.
- Add `rust/src/presets.rs` that embeds and parses the catalog, filters presets by the current OS, and looks up a preset by `id`.
- Ship one preset:
  - id `escape-from-tarkov`
  - name `Escape from Tarkov`
  - platforms `["windows"]`
  - apps: `BEService.exe`, `BsgLauncher.exe`, `EscapeFromTarkov.exe`, `EscapeFromTarkov_BE.exe`, `Vuplex WebView.vuplex`, and `powershell.exe`, all matched by program name.
- Preset entries are validated with the same non-empty/duplicate rules as settings.

### Adding a preset

- Add `Action::AddPreset { id }` and an outcome reporting the preset name plus added and skipped counts.
- A pure helper merges a preset into the current app list, appending only rules not already present under the existing duplicate key and leaving existing order untouched.
- Saving happens once through `settings::save_settings`; if saving fails, no settings are changed.
- If every component is already routed, report success with zero added and the full list skipped.
- Report `"Added N component(s) for <name> (M already routed)."` in the shared status area.

### UI

- In the Applications tab, add an **Add preset...** button next to **Add application...**, using the same busy/edit gating.
- Clicking it opens an **Add preset** modal listing the platform-applicable built-in presets.
- Each preset row shows its name and component list, plus a count of new versus already-routed components.
- The **Add** action is enabled when editing is allowed, the client is not busy, and at least one component is missing; a fully routed preset shows that all components are already routed.
- The modal can be cancelled or closed, and closes after a successful add.
- The existing **Add application...** dialog remains unchanged.

### Documentation

- Update the Windows client guide and quick start to explain built-in presets, the Tarkov bundle, and that components are added as ordinary editable app entries.

## Verification

- Unit tests for catalog parsing, unique preset ids, platform filtering, and the exact Tarkov component list.
- Unit tests for merge behavior: adds missing components in order, skips existing rules, reports counts, and works when all components are already present.
- Action/settings tests confirming one atomic save and unchanged custom apps.
- GUI helper tests for preset availability/counting where practical.
- `cargo test --locked` and Linux/Windows builds pass; release documentation updated.
