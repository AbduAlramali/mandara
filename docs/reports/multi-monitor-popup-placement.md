# Multi-monitor popup / overlay placement (investigation)

Date: 2026-12-27
Status: investigation only (no implementation)

## Reported symptoms

- Clicking a bar button (for example the power/session button) on monitor 2 opens the popup on monitor 1 (the last monitor with actual window interaction), not on monitor 2.
- The launcher opens on the last interacted-with monitor, not necessarily the monitor where it was invoked.
- The launcher can become keyboard-blocked/confusing when opened on one display while interaction/focus context belongs to another display.

## Summary (root cause)

Mandara uses two different "where should this UI appear?" models:

1. **Bar panels / sidebar**: target the bar/output that was clicked (`click_output`), with fallback to the compositor-focused monitor.
2. **Full-screen overlays (launcher, session/power menu, wallpaper picker)**: global boolean state (`launcher_open` / `session_open` / `wallpaper_open`) with no stored target output; the overlay window is opened on `overlay_target_with_output()` which resolves to the **focused monitor**.

The reported bugs match model (2) and model (1) fallback cases.

## Evidence

### 1) "Focused monitor" is global and tracks actual window/focus interaction

`crates/mandara-ui/src/outputs.rs`

- `ActiveMonitor` is a global holding the compositor-focused monitor name and a generation counter (`ActiveMonitor`, `impl Global`).
- `watch_focused_monitor()` refreshes it from compositor navigation/focus changes (`backend.get_monitors()` and picks active monitor). It updates only when generation matches.
- `focused_monitor()` returns `ActiveMonitor.name` or falls back to `hub.focused.monitor` (focused window's monitor).

This is a global "last active/focused monitor", not "monitor where the user clicked a shell button".

### 2) Overlay target selection always prefers focused monitor

`crates/mandara-ui/src/outputs.rs`

- `overlay_output()`:
  - `pick_output(outputs, focused_monitor(cx).as_deref(), &config.displays, SurfaceKind::Overlays)`
- `overlay_target_with_output()` returns `(display, logical_size, output_name)` for that picked output.
- `pick_output()` priority is: focused monitor name (if allowed) -> configured primary -> first allowed output. A disconnected/unmatched selected set falls back to all outputs.

Tests in same file confirm this is intentional for overlays ("opens on the monitor you are on", display rules by `SurfaceKind::Overlays`).

### 3) Launcher/session/picker overlays are opened with no click/output origin

`crates/mandara-ui/src/overlays.rs`

- `Overlays` global stores only window handles: `launcher`, `session`, `picker`.
- `init_overlays()` observes `ShellState` and, when an overlay becomes needed, computes:
  - `let (display, (w, h), output) = ... crate::outputs::overlay_target_with_output(cx)`
- It opens:
  - Launcher via `overlay_spec(SurfaceRole::Launcher, w, h, display)` + `LauncherView::new((w,h), ...)`
  - Session via `overlay_spec(SurfaceRole::Lock, w, h, display)` + `SessionView::new((w,h), output.clone(), ...)`
  - Wallpaper picker via `overlay_spec(SurfaceRole::Launcher, w, h, display)` (with special picker-target handling)
- `overlay_spec()` creates a full-screen overlay layer surface (`Anchor::TOP|BOTTOM|LEFT|RIGHT`, `Layer::Overlay`) with `KeyboardInteractivity::Exclusive`.

`crates/mandara-ui/src/state.rs`

- `set_launcher()` / `set_session()` / `set_wallpaper_picker()` only toggle global booleans and notify; they do not record target output.
- They close competing overlays but do not store origin monitor.

Result: any launcher/session open (bar button, dock button, command, IPC) is placed by focused-monitor resolution at open time.

### 4) Bar button clicks do capture click output, but only for panel/sidebar flows

`crates/mandara-ui/src/shell.rs` (bar item click handlers)

- Bar item click wraps execution in `crate::state::on_bar(&this.monitor, cx, |cx| { ... })`.
- Right-click handler also wraps in `on_bar`.
- Inside that wrapper it either calls plugin click handler or toggles panel.

`crates/mandara-ui/src/state.rs`

- `on_bar(output, cx, f)` sets `click_output = Some(output)`, runs `f`, then clears it.
- `dock()` / panel open computes `self.panel_output = self.opening_output(cx)` when opening a new panel.
- `opening_output()` = `click_output` else `focused_monitor(cx)`, but only if that output has a bar.
- `panel_on(output)` shows panel only on the recorded `panel_output` (or all when none).

This means panel placement is designed to follow the clicked bar output.

### 5) Session/launcher bar buttons bypass panel targeting

`crates/mandara-ui/src/plugins/session.rs`

- Session button: `on_click` reads shell state and calls `s.set_session(open, cx)`.
- Launcher button: calls `s.set_launcher(open, cx)`.
- Sidebar button: calls `s.set_sidebar(open, cx)`.

Because these handlers run inside shell's `on_bar(...)`, `click_output` is set during the call. However:
- `set_sidebar()` uses `opening_output()` and stores `sidebar_output` (correct by design).
- `set_session()` / `set_launcher()` ignore click_output completely (no output stored).

Therefore launcher/session overlays lose the click-origin information and fall back to focused monitor.

### 6) Why this matches the reported case

Example: "closed last window on screen 1, clicked power button on bar on screen 2, power actions appeared on screen 1"

- "Closed last window on screen 1" makes compositor focus/active monitor remain screen 1 (global).
- Clicking power button on screen 2 triggers session handler; handler sets `session_open=true` but not target output.
- `init_overlays()` opens session overlay on `overlay_target_with_output()` -> focused monitor (screen 1).
- Session overlay appears on screen 1.

This is consistent even though the click happened on screen 2.

### 7) Keyboard/input symptom is plausible from current overlay mode

`crates/mandara-ui/src/overlays.rs` overlay spec uses `KeyboardInteractivity::Exclusive` for overlays and opens them as layer-shell overlay surfaces.

Combined with wrong-output placement, this can produce confusing focus/input behavior (an exclusive keyboard-grabbing overlay appears on a different output than the one the user is interacting with). The exact blocked-input behavior depends on compositor focus/layer-shell keyboard routing, but the architecture makes cross-output focus mismatch likely.

## Secondary observations / inconsistencies

- **Commands/IPCs** open launcher/session/panels without bar click context (`desktop_actions::open_panel` calls `set_panel` directly; command handlers toggle/set launcher/session). Focused-monitor fallback is reasonable for keyboard/command invocation, but there is no explicit "invocation source" model.
- **Panel placement has a name-filter dependency**: `opening_output()` only honors `click_output` if the output exists in `ShellState.bars`. If names mismatch, it falls back to focused monitor.
- **Wallpaper picker** has a special one-shot target (`PickerOutput`) used by desktop menu path, but normal launcher/session do not.
- **Hover-driven sidebar** passes output (`hover_sidebar(output, ...)`) and stores it, which is why sidebar can behave better than launcher/session.
- **Popup-style anchored menus inside bar/panels** may be separate from this issue (not fully traced here); the reported symptoms align with overlays/session/launcher path.

## Likely fix directions (for later, not implemented)

1. **Add explicit target output to overlay state** (similar to `panel_output` / `sidebar_output` / `PickerOutput`):
   - store `launcher_output`, `session_output` (and picker already has a mechanism).
   - set them from `opening_output(cx)` when opened by UI action.
2. **Preserve click-origin across the open path**:
   - either pass output into `set_launcher/set_session` or read/capture `opening_output()` inside those setters while `click_output` is active.
3. **For command/IPC opens**, keep focused-monitor fallback (or define a deterministic policy: focused monitor, pointer monitor, or primary).
4. **Consider per-output overlay instances** only if product wants overlays visible on all outputs; current UX appears to expect one overlay on the relevant output.
5. **Add tests** around:
   - opening launcher/session from click context on non-focused output
   - fallback when click output has no bar
   - command invocation fallback to focused monitor
   - no stale click_output leakage

## Files to inspect for implementation

- `crates/mandara-ui/src/outputs.rs` (focused monitor / overlay target selection)
- `crates/mandara-ui/src/state.rs` (`click_output`, `opening_output`, `set_launcher/set_session`)
- `crates/mandara-ui/src/overlays.rs` (`init_overlays`, `overlay_spec`, launcher/session/picker open)
- `crates/mandara-ui/src/shell.rs` (bar click wrapper, launcher anchor publish)
- `crates/mandara-ui/src/plugins/session.rs` (session/launcher buttons)
- `crates/mandara-ui/src/plugins/dock/mod.rs` (launcher toggle from dock)
- `crates/mandara-ui/src/desktop_actions.rs` / command handlers (non-click invocation paths)

## Confidence

- **High** for launcher/session wrong-monitor root cause: code path clearly uses global overlay state + focused-monitor target.
- **High** for click-origin being available for bar clicks but not consumed by launcher/session.
- **Medium** for the exact "typing blocked" mechanism: consistent with exclusive keyboard overlay on wrong output, but compositor-specific focus routing should be confirmed at runtime.

## Review (delegated: code-reviewer + architect)

Validated against current code by `code-reviewer` and `architect` subagents (2026-12-27). Root cause confirmed.

### Corrections / additions

- **Sidebar hover is output-aware** (not only click): `shell.rs` hover/edge paths call `hover_sidebar(&monitor, cx)` (`shell.rs:2218, 4702, 4711`; `state.rs:181-191`). The split is: shell-surface UI (panel/sidebar) stores output; overlay windows (launcher/session, most picker opens) do not.
- **`opening_output()` is bar-surface-specific.** It returns `None` when the chosen output has no bar (`state.rs:130-133`). Good for panels/sidebar, wrong constraint for overlays; overlays must use `pick_output(..., SurfaceKind::Overlays)` eligibility.
- **Launcher/session have extra output-dependent state.** SessionView receives target output for bar/edge/depth logic (`overlays.rs:5102-5109`, `powerctl/session_menu.rs:571-575, 655, 783-785, 983-985`). Launcher uses output for anchor/geometry (`overlays.rs:4451-4458, 4538-4560`; shell publishes anchor per monitor `shell.rs:2558-2581`). Wrong target can misalign attached launcher too.
- **Keyboard symptom nuance.** Overlays are `KeyboardInteractivity::Exclusive` full-screen layer surfaces (`overlays.rs:67-73`). Session menu dismisses on deactivation (`powerctl/session_menu.rs:596-614`); launcher dismissal path differs. Cross-output exclusive-focus confusion is plausible but compositor-specific; runtime verify on MangoWC/Niri/Hyprland.

### Missing invocation paths (must be included)

- Dock launcher icon toggle (`plugins/dock/mod.rs:1020-1023`) and dock menu “Open launcher/Applications” (`plugins/dock/menu.rs:396-399`) — no output.
- Shell edge actions: launcher/session edge opens no monitor (`shell.rs:2216-2218`); sidebar edge does.
- Hot corners / middle-click bar action (`corners.rs:433-436`).
- Main menu launcher/wallpaper/session actions (`plugins/main_menu.rs:257, 267, 383`).
- Bar menu launcher uses `open_launcher_with` with no output (`bar_menu.rs:185-207`); panel toggles there call `toggle_panel` without `on_bar` context.
- `open_launcher_with()` seeds launcher globally (`overlays.rs:2653-2678`), used by overview typing (`overview_typing.rs:257-266`) and bar menu.
- Desktop widget Search action (`desktop_actions.rs:64`).
- Commands/IPC: launcher/session commands (`plugins/session.rs:133-171`, `plugins/core_commands.rs:356-395`), wallpaper picker command (`plugins/wallpaper.rs:51-84`) — no origin; focused-monitor fallback is acceptable but should be explicit.
- Wallpaper picker: desktop menu already sets one-shot `PickerOutput` before open (`desktop_menu/mod.rs:612-616`, `overlays.rs:5047-5129`) but `init_overlays()` consumes/drops target each observe and only uses it when opening a new picker (`overlays.rs:5101-5148`). Bar/command/corner/main-menu picker opens have no target.

### Risks / regressions to guard

- **Stale target after close/reopen** (high): clear or recompute on close; never reuse old output for command reopen.
- **Leaked click context** (high): keep `on_bar` clear invariant; avoid async/re-entrant leaks.
- **Bar-presence dependency** (medium): do not use `opening_output()` for overlays (breaks dock-only/no-bar outputs).
- **Picker dual-source conflict** (medium): define precedence (explicit picker target > stored overlay target > focused fallback) and one-shot consumption semantics.
- **Per-output overlay instances** (not recommended now): multiplies exclusive keyboard surfaces and complicates dismiss/IPC.
- **Compositor-specific focus routing** (medium): verify runtime on MangoWC/Niri/Hyprland.

## Concrete plan (phased, no implementation yet)

### Phase 1 — Fix launcher/session placement (reported bug)

1. **Add explicit overlay target state** in `state.rs` (or small overlay-target helper):
   - `launcher_output: Option<String>`, `session_output: Option<String>`.
   - Set only on closed->open transition; clear on close.
   - Resolve UI-invoked open target: explicit output arg OR current `click_output` OR `focused_monitor(cx)` fallback.
   - Validate with `pick_output`/overlay display eligibility (`SurfaceKind::Overlays`), **not** `bars.contains`.
2. **Plumb known output contexts**:
   - Add `set_launcher_on/set_session_on(open, output: Option<&str>, cx)` (or equivalent) and make existing setters delegate.
   - Keep bar clicks working (already inside `on_bar`).
   - Pass monitor explicitly where known: shell edge actions, bar menu launcher action, dock launcher toggle/menu, corners (when monitor known), main menu (if output known), `open_launcher_with(..., output)`.
   - Commands/IPC/overview typing: no origin => focused-monitor fallback (explicit policy).
3. **Make `init_overlays()` consume stored target**:
   - Resolve stored launcher/session output to display/size/name via outputs list; if missing/disallowed/disconnected, fallback to focused monitor via `pick_output`.
   - Pass resolved output name to SessionView (already supported); align launcher’s resolved output/anchor with actual chosen target.
4. **Reopen semantics**: if handle missing but state open, reopen on stored target; do not move an already-open exclusive overlay.

### Phase 2 — Unify wallpaper picker target

5. Fold `PickerOutput` into same model or make it a typed one-shot override with clear precedence:
   - desktop-menu explicit target wins;
   - otherwise stored/click target;
   - otherwise focused monitor.
6. Don’t drop one-shot target on unrelated observes while picker is already open (define/implement explicit behavior).

### Phase 3 — Policy/tests/docs

7. Add unit tests (`outputs.rs` / `state.rs`): click-context open on non-focused output, focused fallback for command/no-context, no click_output leak, disconnected/disallowed target fallback, picker precedence.
8. Runtime sandbox verification matrix (MangoWC/Niri/Hyprland, 2 outputs): bar button, dock, edge, corner, bar menu, main menu, command/IPC, desktop-menu wallpaper picker; confirm placement + keyboard focus/dismiss behavior.
9. Add short debug tracing for resolved overlay target (source/requested/resolved/reason) during implementation; keep at debug level if useful.

## Suggested implementation order (files)

1. `crates/mandara-ui/src/state.rs` (target fields + setter API)
2. `crates/mandara-ui/src/overlays.rs` (`init_overlays` target resolution)
3. `crates/mandara-ui/src/outputs.rs` (small helper for resolving explicit overlay output, if needed)
4. Call sites: `plugins/session.rs`, `shell.rs`, `plugins/dock/*`, `bar_menu.rs`, `corners.rs`, `plugins/main_menu.rs`, `desktop_actions.rs`, `plugins/core_commands.rs`, `overview_typing.rs`, wallpaper picker paths
5. Tests in `state.rs` / `outputs.rs`

## Follow-up investigation (2026-12-28): click-to-focus-monitor and dismiss-on-focus-change

### Additional reported requirements

- Clicking by mouse on desktop on monitor X does not move the focus to that monitor; this should be fixed. This also includes clicking on bar, dock, or on anything on that window - should move the focus to that window.
- When launching the Launcher on a monitor, or any other display popup, moving focus from that monitor to another (either by clicking by mouse on desktop or on a window in another monitor) should remove the launcher window/popup open on the other monitor.

### Findings

#### A) Mandara active-monitor state is compositor-event-driven only

- `ActiveMonitor` is a global updated only by `watch_focused_monitor()` (`crates/mandara-ui/src/outputs.rs`).
- `watch_focused_monitor()` observes Hub `NAVIGATION|FOCUS` domains and asks the compositor backend for monitors, then keeps the active monitor name (`backend.get_monitors().ok()... find(|m| m.active)`).
- No code path sets `ActiveMonitor` from shell/UI mouse clicks.
- `on_bar(output, ...)` (`crates/mandara-ui/src/state.rs`) records only `click_output` temporarily for panel/sidebar targeting; it does **not** update `ActiveMonitor`.
- There is no compositor backend API for focusing an output/monitor (no `focus_monitor`/`focus_output` in `crates/mandara-compositor/src`).

**Implication:** clicking Mandara shell surfaces (bar, dock, sidebar/panel content inside the shell surface) does not update Mandara's `focused_monitor()` unless the compositor emits a navigation/focus change that `watch_focused_monitor()` observes. This keeps overlay placement and any focused-monitor routing stale.

#### B) "Clicking desktop on monitor X" is partly outside Mandara

- The desktop/background is not a normal GPUI interactive window in the same way as shell surfaces; Mandara's backdrop is rendered via the shm backdrop path (`crates/mandara-ui/src/backdrop`, per project architecture). A raw click on empty desktop/background may not be delivered to Mandara UI code.
- If the compositor does not change active monitor/focused output on that click, Mandara also cannot learn it from compositor events.
- Shell surfaces (bar/dock/sidebar area) *are* Mandara layer surfaces and do receive mouse events; these can update Mandara's active monitor.

**Implication:** "desktop click moves focus" may require compositor behavior and/or an explicit compositor integration; "click bar/dock/anything on Mandara shell window moves focus" is fixable inside Mandara.

#### C) Overlay dismissal is inconsistent

- Session menu observes window activation and closes on deactivation after settle (`crates/mandara-ui/src/powerctl/session_menu.rs`, `observe_window_activation` + `deactivate_task` + `close(cx)`), guarded by `focus_loss_dismisses`.
- Launcher (`crates/mandara-ui/src/overlays.rs`) has `close()` but no `observe_window_activation` / deactivation dismissal path.
- Overlays are singleton global windows (launcher/session/picker) with no stored target output (see main report). They are not closed when Mandara's active monitor changes.

**Implication:** requested behavior "moving focus from that monitor to another should remove launcher/popup open on the other monitor" is not implemented. Session may sometimes close on deactivation (compositor-dependent), launcher will not.

### What needs to change (design direction)

1. **Track shell interaction monitor explicitly (Mandara-side focus hint).**
   - Add a small API to set ActiveMonitor / "last interacted monitor" from UI click paths (bar shell mouse-down, dock click areas, panel/sidebar interactions, desktop menu interactions where applicable).
   - Keep compositor-reported focus as authoritative when present; define precedence (recent local click vs compositor event) to avoid flapping.
   - This fixes Mandara routing even when compositor doesn't emit monitor-focus changes for layer-shell clicks.

2. **Make overlay ownership explicit.**
   - Store overlay target output for launcher/session/picker (per main report).
   - On active-monitor change (or window activation/focus change mapped to output), close overlay if its target output != newly focused/interacted monitor.
   - Apply to launcher, session, wallpaper picker, and any other global popup overlays (audit list).

3. **Deactivation/monitor-change dismissal policy.**
   - Launcher should gain the same deactivation-aware dismissal policy as session (with care for text input/focus grabs).
   - Also dismiss on monitor/output mismatch when focus moves to another monitor.
   - Avoid closing when the user is interacting with the overlay itself or when reopen/move is intended.

4. **Compositor-level focus (best-effort).**
   - If product requires real compositor keyboard focus to move to that output/window, add backend capability where supported; otherwise document limitation.
   - For layer-shell bar/dock surfaces, "focus that window" may mean keyboard interactivity/focus on that shell surface, not focusing an app window.

### Risks

- Updating ActiveMonitor from clicks can fight compositor-reported focus (race/flap) unless generation/precedence is defined.
- Auto-closing launcher on monitor change can be surprising if user intended to move pointer back; define "focus moved", not "pointer moved".
- Layer-shell keyboard focus differs by compositor (MangoWC/Niri/Hyprland) and by surface interactivity.
- Desktop background clicks may be unobservable by Mandara; may remain compositor-dependent.

### Runtime checks needed

- 2+ monitors: click bar/dock/panel/sidebar on inactive monitor -> Mandara focused monitor updates and next command/overlay targets that monitor.
- Open launcher on monitor A, click bar/desktop/window on monitor B -> launcher closes.
- Same for session menu and wallpaper picker.
- Ensure clicking inside overlay does not dismiss it.
- Verify no dismissal loop when overlay opens and receives focus.
- Verify behavior on MangoWC, Niri, Hyprland.

## Niri-specific feasibility (2026-12-28)

User environment: Niri.

### What Niri provides

- `niri msg action focus-monitor --help` confirms `FocusMonitor <OUTPUT>` exists (focus a monitor by output name). Niri also exposes directional focus-monitor actions.
- Mandara’s Niri backend (`crates/mandara-compositor/src/niri.rs`) already uses Niri IPC actions and determines active monitor via `FocusedOutput` (`get_monitors()` -> `monitors()`).
- `watch_focused_monitor()` refreshes Mandara active monitor on Hub `NAVIGATION|FOCUS` changes, which Niri emits for workspace/window/focus-related events (e.g. `WorkspaceActivated`, `WindowFocusChanged` mapped in `NiriState::apply()`).

### Can the desktop-click focus problem be solved on Niri?

**Yes for Mandara shell surfaces (bar/dock/sidebar/panel/popup windows):**
- On mouse-down/click on a shell surface belonging to output `X`, Mandara can:
  1. update its own `ActiveMonitor` immediately (for routing/overlay target), and
  2. send Niri action `FocusMonitor { output: "X" }` via the Niri backend (best-effort).
- This solves: “clicking on bar, dock, or on anything on that window should move the focus to that window/monitor”.

**Partially / limited for true empty-desktop background clicks:**
- Mandara’s full-screen layer surface passes transparent clicks through to windows below. Empty wallpaper/background areas are not reliably observable by Mandara without claiming input (which would break click-through).
- If the click passes through to an app window, Niri/app focus changes normally and Mandara already observes it.
- If the click passes through to truly empty Niri background and Niri does not treat it as monitor-focus change, Mandara cannot detect it. Niri `focus-follows-mouse` is a movement-based workaround (not click-based).

### Recommended Niri implementation

- Add a backend action for focusing output (Niri: `FocusMonitor` by output name; no-op/unsupported on others unless equivalent exists).
- On shell-surface pointer-down/click, call it for the surface’s output and update Mandara active monitor.
- When active monitor changes to another output, dismiss global popups (launcher/session/wallpaper picker/other overlay popups) whose target output differs (matches requested behavior).
- Verify on Niri with 2+ outputs: bar click, dock click, panel click, popup click, empty-desktop click, window click.

### "Can't Niri tell Mandara?" (empty desktop click)

Niri *can* tell Mandara about focus/output changes, and Mandara already listens:

- Niri backend subscribes to Niri `EventStream` (`subscribe_events()` in `crates/mandara-compositor/src/niri.rs`).
- It maps `WorkspaceActivated { focused: true }` to Navigation updates, and `WindowFocusChanged` / window events to Focus/Clients updates (`NiriState::apply()`).
- `watch_focused_monitor()` (`crates/mandara-ui/src/outputs.rs`) refreshes active monitor on Hub `NAVIGATION|FOCUS` by querying Niri `FocusedOutput`.

So if Niri changes focused output/workspace, Mandara should see it.

Why empty-desktop click still fails in this case:
- A click on Mandara's transparent shell-layer area is delivered to (or passes through) Mandara's layer surface stack, not to Niri's native workspace background as a normal workspace-focus click. Niri therefore may not emit a workspace/output focus change.
- Result: no event -> Mandara keeps stale active monitor.

Conclusion: Niri IPC is not the blocker; the blocker is that the click is not a Niri workspace-focus action. Fix by making Mandara handle the click on its shell surface (set ActiveMonitor + send Niri `FocusMonitor <output>`), or by having a dedicated desktop surface/input policy that can report clicks without breaking click-through.
