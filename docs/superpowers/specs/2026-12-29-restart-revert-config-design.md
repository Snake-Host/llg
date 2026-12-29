# Restart and Revert on Configuration Drift — Design

## Intent and why

Users should be able to change the routing tier or routed applications while LLG is running, without stopping it first, and apply those changes with a Restart button. If the edits are undone, or reverted, Restart should disable again because the saved configuration matches the running one.

## Goals and non-goals

- Goals: allow tier and application edits while running; show Start, Stop, Restart, and Revert in a fixed footer on every tab; enable Restart only while running with tier/app drift; enable Revert only in the same circumstances; grey both out when current settings match the applied settings again.
- Non-goals: hot-reloading the running tunnel without a restart; tracking WireGuard config or dependency changes as drift; changing CLI behavior.
- Anti-goal: losing or altering the saved WireGuard config when reverting routing changes.

## Constraints

- Drift covers only routing tier and routed applications (including Reset to defaults, which changes them). WireGuard import and dependency changes are outside drift; WireGuard import stays blocked while running.
- The applied configuration is the snapshot loaded by `Engine::start`; it lives in memory for the running session and is cleared on stop or failed start.
- Configuration edits are blocked only while a background operation is busy, not merely while LLG is running.

## Approaches

1. **In-memory applied snapshot (chosen).** The engine stores the tier and apps it loaded on a successful start. The GUI compares that snapshot with the current saved settings. Simple, matches the GUI owning the running engine, no state-file schema change.
2. **Persisted runtime snapshot.** Write applied config into `llg-runtime.json`. Adds schema and CLI bookkeeping for external-process cases the GUI cannot encounter because it stops outside LLG instances at launch.

## Decided behavior

- `Engine` records an `AppliedConfig` (tier + apps) only after a successful start, exposes it while running, and clears it on stop.
- The footer is fixed at the bottom of the window and is shown on Config, Applications, and Traffic. It contains Start LLG, Stop LLG, Restart LLG, and Revert changes.
- While running, tier selection, Add/Remove application, and Reset to defaults are allowed. Hints say restart is needed to apply changes rather than telling the user to stop LLG.
- Drift is true only when running, an applied snapshot exists, and current settings differ from it in tier or apps.
- Restart and Revert are enabled only when not busy and drifted (Restart also keeps the existing dependency-ready requirement). Both disable automatically when settings return to the snapshot.
- Restart is one background action that stops and then starts LLG with the newly saved config; the updated start records a new snapshot, clearing drift.
- Revert is a background action that saves the engine's applied tier and apps back to settings without stopping LLG, then refreshes the UI; drift clears and Restart/Revert grey out.
- If Restart stops successfully but the new start fails, LLG remains stopped and the normal error is shown.

## Left to the builder

Implementation details of snapshot storage and comparison, footer layout in egui, action outcomes/messages, and test coverage for drift detection, gating, restart, and revert.
