# Plan: Mandara Multi-Monitor Greeter + NixOS Studio Integration

> Status: Proposed — not implemented.
>
> **Implementation rule:** Inspect existing architecture and conventions before modifying anything. Reuse existing abstractions, configuration patterns, error handling, and naming conventions. Do not introduce parallel systems or host-specific assumptions.

## Goal

Implement two independent improvements:

1. **Multi-monitor greeter:** Display an independent, correctly sized greeter interface on every configured output, without stretching one interface across the combined desktop.
2. **NixOS integration:** Make Mandara Studio compatible with NixOS's declarative system configuration without attempting to modify NixOS-managed systemd files or other immutable paths.

Preserve existing Mandara functionality, configuration compatibility, wallpaper effects, and support for ordinary Linux distributions.

---

# 0. Preliminary investigation — required before implementation

Before modifying source code:

- Inspect the existing greeter initialization and window lifecycle.
- Inspect how the current UI framework represents displays, output identifiers, logical bounds, and scale factors.
- Inspect how windows or layer-shell surfaces can be associated with individual outputs.
- Inspect keyboard focus, pointer input, and authentication state management.
- Inspect existing configuration loading, CLI argument handling, defaults, and serialization conventions.
- Inspect the existing NixOS module and upstream Mandara NixOS integration.
- Inspect Studio's complete systemd update and configuration-writing paths.
- Inspect how Mandara currently determines its configuration directory and configuration precedence.

Document the findings and identify any framework limitations before choosing an implementation.

**Important:** Do not assume that the existing UI framework supports multiple independent fullscreen windows or layer-shell surfaces simply because it exposes a display collection. Verify the actual APIs and compositor behavior first.

If the framework cannot support the required behavior without substantial architectural changes, document the limitation and propose the smallest compatible alternative.

---

# 1. Multi-monitor greeter

## 1.1 Display configuration

Extend the existing greeter configuration using the project's established configuration conventions.

Introduce a display configuration section with:

- `mode`: `all` or `selected`.
- `outputs`: optional list of output identifiers used by `selected` mode.

Expected defaults:

- Mode: `all`.
- Outputs: empty list.

Requirements:

- Use an enum or equivalent validated representation rather than an unrestricted string, following existing project conventions.
- Support existing configuration files that do not contain the new section.
- Preserve backward compatibility through defaults.
- Reuse existing serialization and deserialization patterns.
- Do not introduce duplicate configuration representations.

Example configuration:

```toml
[display]
mode = "all"
outputs = []
```

The actual configuration structure and field naming must follow the conventions already used in the repository.

## 1.2 Output discovery and selection

Implement output selection independently of window creation.

Requirements:

- Discover outputs dynamically from the existing display abstraction.
- `all`: target every currently available output.
- `selected`: target only outputs matching configured identifiers.
- Match using stable connector/output identifiers wherever available.
- Do not rely on monitor descriptions, manufacturer names, or model names as primary identifiers.
- Do not hardcode connector names, display resolutions, or a particular monitor count.
- Handle missing, disconnected, and unavailable outputs safely.

For `selected` mode:

- If at least one configured output matches, use the matching outputs.
- If none match, follow an explicitly documented fallback policy.
- Prefer falling back to all available outputs, with a clear warning, to avoid an inaccessible login screen.
- Never silently produce an empty greeter session.

If the framework does not expose stable output identifiers, investigate the available identifier and document its stability limitations rather than inventing a matching scheme.

## 1.3 Independent display surfaces

Replace the current single-surface assumption with an architecture that can render one independent greeter surface per selected output.

Each surface must:

- Be associated with its intended output.
- Use that output's actual logical bounds.
- Respect that output's scale factor.
- Have independent fullscreen or layer-shell placement.
- Render the interface without stretching across the combined desktop.
- Preserve the existing visual design and interaction behavior.

Important implementation details:

- Use the framework's logical-coordinate and scaling conventions correctly.
- Do not multiply logical dimensions by the scale factor unless the framework explicitly requires physical-pixel dimensions.
- Do not reuse the hardcoded `1920×1080` bounds.
- Do not assume displays share the same resolution, scale factor, orientation, or position.
- Do not assume that all outputs are arranged horizontally.
- Avoid duplicating authentication or application state between surfaces.

### Shared application state

All greeter surfaces must share one underlying application/authentication state.

Examples:

- Authentication status is shared.
- Login errors and status messages are consistent.
- Authentication requests cannot execute independently on multiple surfaces.
- A successful login terminates or transitions the greeter session consistently.
- Sensitive input is not accidentally duplicated or exposed across surfaces.

### Keyboard and pointer interaction

Do not assume that every surface can simultaneously own keyboard focus.

Implement an explicit input-focus policy based on the actual Wayland and UI-framework capabilities.

Requirements:

- A user can interact with the login interface on any supported output.
- Keyboard focus can be acquired or transferred predictably.
- Only the appropriate surface receives keyboard input at a time.
- Password input is not broadcast to other surfaces.
- Pointer interaction and focus changes behave consistently.
- Authentication remains functional when the focused output changes.

If the compositor or framework restricts keyboard interactivity to one surface, implement a compatible focus-transfer strategy or document the limitation.

## 1.4 Output lifecycle

The implementation must account for output changes while the greeter is running.

Handle:

- Output connection.
- Output disconnection.
- Output configuration changes.
- Resolution changes.
- Scale-factor changes.
- Output removal while a greeter surface is active.

Requirements:

- Create surfaces for newly eligible outputs.
- Remove surfaces for disconnected outputs.
- Recalculate bounds and scaling when display configuration changes.
- Avoid stale display references.
- Avoid crashes or an unusable greeter when the primary output disappears.
- Keep the shared authentication state valid during output changes.

If live output hotplug is unsupported by the framework, document that limitation and ensure the greeter remains safe until the session restarts.

## 1.5 Resource management

Multiple surfaces must not unnecessarily duplicate expensive resources.

Investigate reuse of:

- Wallpaper image data.
- Decoded textures.
- Shared application state.
- Authentication services.
- Configuration data.

Rendering may be independent per output, but shared resources should remain shared where the existing architecture permits it.

---

# 2. NixOS module integration

## 2.1 Remove the obsolete workaround

In the NixOS desktop module:

- Remove `greeterOnMain`.
- Remove `my.greeter.mainOutput`.
- Remove the associated `wlr-randr` parsing and output-disabling logic.
- Do not replace it with another host-specific output workaround.

The greeter itself should own output discovery and selection.

## 2.2 Declarative display configuration

Expose the new display settings through the existing NixOS module using the repository's established option conventions.

The module should provide:

- Display mode.
- Selected output identifiers.

Defaults should preserve upstream behavior and should not require users to configure their hardware manually.

Requirements:

- Validate values through NixOS option types.
- Pass arguments safely without shell-injection risks.
- Avoid constructing invalid command-line arguments when the output list is empty.
- Keep the configuration usable on different hosts and display setups.
- Avoid duplicating settings already available through Mandara's configuration file.

Prefer using the existing configuration-file mechanism if it is the project's established way to configure the greeter. Only introduce CLI arguments where they are genuinely needed.

## 2.3 Greeter service and fallback

- Keep the existing NixOS-managed display-manager/service integration.
- Keep an alternative greeter available through declarative NixOS configuration.
- Do not make the alternative greeter depend on Mandara's runtime configuration.
- Ensure the fallback can be selected without manually modifying systemd files.
- Do not change the active display manager unexpectedly as part of this feature.

The configuration should remain reproducible through the host's NixOS configuration and work across multiple hosts without hardcoded paths or connector names.

---

# 3. NixOS compatibility in Mandara Studio

## 3.1 Detect NixOS reliably

Implement operating-system detection using existing project conventions.

Prefer checking the operating-system identification in `/etc/os-release` and/or the NixOS marker file `/etc/NIXOS`.

Do not rely solely on `NIXOS_VERSION` being present in the environment.

Keep detection isolated and testable.

## 3.2 Separate configuration from systemd management

On ordinary Linux distributions:

- Preserve the existing systemd integration behavior.
- Preserve existing service-update functionality.

On NixOS:

- Never attempt to write to `/etc/systemd/system`.
- Never attempt to modify NixOS-managed systemd unit files or generated drop-ins.
- Do not attempt to make immutable system paths writable.
- Do not use permission changes, direct symlinks, or imperative systemd modifications as workarounds.

Instead, explain that the service is managed declaratively and that changes must be applied through the user's NixOS configuration.

## 3.3 Configuration ownership

Do not assume `/etc/mandara/greeter.toml` is writable on NixOS.

Investigate the existing greeter configuration-loading mechanism and choose a compatible declarative integration.

Preferred approach:

- The NixOS module generates the system greeter configuration declaratively.
- The generated configuration is included through the appropriate NixOS-managed configuration mechanism.
- Studio does not overwrite the generated system configuration.

For Studio, provide an appropriate NixOS workflow:

- Show the relevant configuration changes or generate a NixOS configuration snippet.
- Clearly explain where the user should place the generated configuration.
- Explain that a NixOS rebuild is required to apply system-level changes.
- Do not automatically edit arbitrary NixOS configuration files without an explicitly configured destination and user approval.

If Studio needs to persist user-editable greeter settings, use an appropriate user-owned configuration location rather than a NixOS-managed system path.

## 3.4 Apply behavior and messaging

When Studio detects NixOS and the user requests a system-level greeter update:

- Skip imperative systemd modification.
- Do not partially apply system-level changes.
- Show a clear explanation that NixOS owns the service configuration.
- Provide the generated configuration or actionable instructions.
- Tell the user to rebuild their NixOS configuration.

Example message:

> NixOS detected. The greeter service is managed declaratively. Update your NixOS configuration with the generated settings, then run `sudo nixos-rebuild switch --flake .#<hostname>`.

Do not display a success message implying that the system service was updated when only a configuration file or snippet was generated.

## 3.5 Transactional behavior

Review existing atomic configuration-writing logic and preserve it.

Requirements:

- Avoid partially written configuration files.
- Preserve existing configuration if an update fails.
- Report failures accurately.
- Do not claim that a system-level update succeeded if the required NixOS rebuild has not occurred.

---

# 4. Wallpaper rendering and sharpness — separate investigation

Keep the current wallpaper behavior unchanged:

- `ken_burns = 0.06`
- `parallax = 14.0`
- `depth_effect = true`
- `auto_split = true`

Do not disable or weaken these effects as a workaround.

Investigate the reported sharpness issue independently.

Inspect:

- Backdrop rendering pipeline.
- Render-target dimensions.
- Output scale-factor handling.
- Viewporter usage.
- Texture and buffer scaling.
- Whether rendering resolution is lower than the output's native resolution.

Do not assume `wp_viewporter` is the cause without evidence.

The objective is to render each backdrop at an appropriate resolution for its target output while preserving existing effects.

Keep this investigation separate from the multi-monitor implementation so that changes can be tested and reverted independently.

---

# 5. Compatibility and code quality requirements

Apply these requirements to all changes:

- Follow existing naming, formatting, module organization, and error-handling conventions.
- Reuse existing abstractions instead of introducing parallel implementations.
- Keep shared code independent of any particular host or monitor.
- Avoid hardcoded resolutions, connector names, usernames, hostnames, and filesystem paths.
- Preserve existing configuration compatibility.
- Avoid unnecessary dependencies.
- Avoid unrelated refactoring.
- Do not weaken authentication, session security, or system configuration integrity.
- Do not change default behavior for ordinary single-monitor installations unless required.
- Ensure errors are handled explicitly rather than silently ignored.
- Keep the multi-monitor renderer, NixOS integration, and wallpaper investigation independently testable.

Before adding new public APIs or configuration fields, verify that equivalent functionality does not already exist.

---

# 6. Testing

## 6.1 Greeter configuration tests

Test:

- Existing configuration without a `[display]` section.
- Default `all` mode.
- `selected` mode with valid identifiers.
- `selected` mode with multiple identifiers.
- Missing output identifiers.
- Empty output list.
- Invalid display mode.
- Invalid or malformed configuration.

## 6.2 Display tests

Test across different display configurations:

- One display.
- Two displays with equal resolutions.
- Two displays with different resolutions.
- Different scale factors.
- Different display positions.
- Portrait and landscape orientations.
- More than two displays.
- Selected output mode.
- Missing selected output.
- Output disconnection and reconnection.
- Resolution and scale-factor changes.

Verify that each greeter surface has the correct logical bounds and scaling and is not stretched across other outputs.

## 6.3 Interaction and authentication tests

Verify:

- Login works from each supported display.
- Keyboard focus transfers correctly.
- Password input is received by only the intended surface.
- Authentication state is shared.
- Duplicate authentication requests are prevented.
- Successful authentication transitions the entire greeter session.
- Disconnecting the focused display does not leave the greeter unusable.

## 6.4 NixOS tests

Verify:

- NixOS detection works.
- Studio does not attempt to write systemd drop-ins on NixOS.
- Studio does not assume `/etc/mandara` is writable.
- The NixOS module evaluates successfully.
- The generated configuration is available to the greeter.
- The service configuration remains declarative.
- The alternative greeter remains selectable.
- A rebuild applies the configuration correctly.

## 6.5 Other Linux distributions

Verify that:

- Existing imperative systemd integration still works.
- Existing configuration behavior remains compatible.
- The NixOS-specific workflow does not affect other distributions.

## 6.6 Build and regression tests

- Build Mandara from source.
- Run relevant Rust tests.
- Run formatting and lint checks used by the repository.
- Evaluate the NixOS configuration.
- Build the NixOS system configuration.
- Test the actual greeter under the intended compositor/session environment.

Do not rely exclusively on launching a separate Niri session as proof that the production greetd/Cage integration works. Test the actual service command and environment as well.

---

# 7. Implementation sequence

Implement in independently reviewable stages:

1. **Investigation:** Verify framework capabilities, current architecture, configuration conventions, and NixOS integration.
2. **Display abstraction:** Implement and test output discovery and selection without changing window creation.
3. **Multi-surface renderer:** Implement independent surfaces and shared application state.
4. **Input and lifecycle:** Implement focus handling, output changes, and resource cleanup.
5. **NixOS module:** Integrate display configuration declaratively and remove the obsolete wrapper.
6. **Studio NixOS integration:** Separate imperative systemd operations from declarative NixOS configuration.
7. **Wallpaper investigation:** Diagnose and fix sharpness independently if the root cause is established.
8. **Regression testing:** Validate multi-monitor, single-monitor, NixOS, and ordinary Linux behavior.

Do not combine all stages into one large change. Each stage should build and pass its relevant tests before proceeding.

---

# 8. Exact files to investigate

These are starting points, not an exhaustive list. Inspect related modules and call sites before deciding the final scope.

| File | Intended responsibility |
|---|---|
| `crates/mandara-greeter/src/config.rs` | Display configuration and backward-compatible defaults |
| `crates/mandara-greeter/src/cli.rs` | CLI integration, only if needed |
| `crates/mandara-greeter/src/lib.rs` | Display selection and greeter initialization |
| Related greeter UI/window modules | Independent surfaces, shared state, and input handling |
| `crates/mandara-studio/src/app/greeter_page.rs` | NixOS-aware Studio behavior |
| Related Studio service/configuration modules | Prevent imperative writes to NixOS-managed paths |
| Existing NixOS module files | Declarative greeter and display configuration |
| `hosts/<host>/...` | Host-specific configuration only when genuinely needed |
| `crates/mandara-ui/src/backdrop/mod.rs` | Backdrop rendering investigation |
| Related backdrop paint/rendering files | Resolution, scaling, and buffer behavior |

Do not assume every listed file must change. Modify only files required by the existing architecture.

---

# 9. Acceptance criteria

The work is complete only when:

1. Every selected display can show an independent greeter interface.
2. Each interface uses the correct output bounds and scale.
3. Authentication and application state remain shared and secure.
4. Input focus works predictably across displays.
5. Output changes do not cause crashes or unusable login sessions.
6. Existing single-monitor behavior remains functional.
7. Existing greeter configuration files remain compatible.
8. NixOS Studio operations never imperatively modify NixOS-managed service files.
9. NixOS greeter configuration is reproducible through declarative configuration.
10. Ordinary Linux distributions retain their existing service-management behavior.
11. Wallpaper effects remain enabled and unchanged.
12. The changes follow existing repository conventions and introduce no host-specific assumptions.

---

# 10. Constraints and approval

- This plan is proposed only.
- Do not modify source files, NixOS configuration, service files, or generated configuration until explicitly approved.
- First return the investigation findings, architectural limitations, proposed file changes, and implementation risks.
- Identify any requirement that cannot be implemented safely with the current framework.
- Do not claim full multi-monitor support until the acceptance tests pass on different display configurations.
