# Fork Notes (AbduAlramali/mandara)

This file tracks **fork-specific changes** that differ from upstream (`theHamdiz/mandara`) and must be preserved when syncing upstream.

Keep this updated when fork-only behavior/workflows are added.

## What this fork adds (keep these)

### 1) Greeter multi-monitor support (NixOS/Niri kiosk path)
- Greeter supports per-output layer-shell surfaces (not one stretched window) and display selection.
- Config: `[display] mode = "all" | "selected"`, `outputs = ["eDP-1", ...]` (backward-compatible defaults).
- CLI: `--display-mode`, `--display-outputs`.
- Shared auth worker/fanout across surfaces; auth ownership/cancel/start guards prevent duplicate session start and cross-surface leaks/races.
- Primary greeter surface prefers Mandara primary display (`displays.primary`) when selected; only primary gets exclusive keyboard/initial focus, and Niri gets a best-effort `focus-monitor` to align pointer/focus.
- NixOS module uses **Niri kiosk** for greeter (`/etc/mandara/greeter-niri.kdl`) with `--layer-shell`; cage fullscreen workaround removed.
- NixOS module options: `programs.mandara.greeter.displayMode` / `displayOutputs` (`null` means “use /etc/mandara/greeter.toml”).
- Studio greeter/display UX:
  - Displays selection card in Login manager.
  - Apply buttons use pkexec/admin flow (password prompt) on NixOS.
  - Displays Apply installs only `/etc/mandara/outputs-niri.kdl` (greeter arrangement).
  - Greeter Apply installs only `/etc/mandara/greeter.toml`.
- Greeter config apply command split/addition:
  - `mandara greeter apply-config --from ...` (greeter config only)
  - `mandara greeter apply-outputs --from ...` (Niri outputs arrangement for greeter compositor)

Key files (usually keep ours unless upstream adds equivalent intentionally):
- `crates/mandara-greeter/src/{config.rs,lib.rs,view.rs,auth.rs,cli.rs}`
- `crates/mandara-studio/src/app/{greeter_page.rs,greeter_page/manager.rs,displays_page.rs}`
- `nix/nixos-module.nix`
- `crates/mandara-i18n/locales/*.toml` (new greeter/display strings)

### 2) Upstream sync workflow for this fork
- `upstream` remote points to `https://github.com/theHamdiz/mandara.git`.
- `upstream-sync` branch + draft PR track upstream main.
- `cargo xtask sync-upstream` refreshes local `upstream-sync` from `upstream/main` (default: no push; use `--push` manually).

Key files:
- `xtask/src/main.rs` (`sync-upstream`)

### 3) Local plans/reports (fork context)
- `docs/plans/mandara-multimonitor-greeter.md`
- `docs/reports/multi-monitor-popup-placement.md`
- `docs/reports/release-and-update-system.md`
- `docs/plans/release-automation-and-updater.md`

## What to keep when merging upstream

Always preserve:
- Greeter multi-output/layer-shell logic and shared-auth safety guards.
- NixOS niri-kiosk greeter path (do **not** regress to cage stretched fullscreen).
- The split between greeter config apply and outputs apply (unless deliberately redesigned).
- Studio password-prompt Apply flows for greeter/display settings.
- `sync-upstream` xtask command and fork sync docs.
- This file (`FORK_NOTES.md`).

Be careful with upstream overlap:
- `crates/mandara-ui/src/{overlays.rs,outputs.rs,state.rs,shell.rs}`: upstream has overlay/monitor placement fixes; merge carefully (upstream may solve shell overlay placement, but not greeter multi-monitor).
- `crates/mandara-greeter/*` and `crates/mandara-studio/src/app/greeter_page*`: expect conflicts.
- `nix/nixos-module.nix`: keep greeter display options + niri kiosk behavior.
- `xtask/*` and `.github/workflows/*`: keep fork-specific release/sync automation; upstream xtask has frequent formatting/feature churn.

## Safe upstream merge procedure

1. **Do not merge directly on a dirty tree.** Commit/stash first.
2. Update upstream tracking branch (no push by default):
   ```bash
   cargo xtask sync-upstream
   # optional: push branch/PR
   cargo xtask sync-upstream --push
   ```
3. Merge on a temp/review branch, not directly on your feature branch:
   ```bash
   git checkout -b merge/upstream-into-<branch> <your-branch>
   git merge --no-ff upstream-sync
   ```
4. Resolve conflicts with this rule:
   - keep our fork behavior listed above
   - take upstream fixes where they don’t break it
   - for overlay/monitor logic, prefer the solution that is correct for both shell overlays and greeter use-cases
5. Run checks before pushing:
   ```bash
   cargo check -p mandara-greeter -p mandara-studio
   cargo test -p mandara-greeter --lib
   cargo test -p mandara-i18n
   ```
6. Only then merge/cherry-pick into the target branch and push manually.

## Notes
- On NixOS, greeter display selection can be managed by `/etc/mandara/greeter.toml` (Studio + apply-config) unless Nix module `displayMode/displayOutputs` are explicitly set.
- Real greeter runtime verification still needs physical multi-monitor NixOS + greetd + Niri kiosk testing.
