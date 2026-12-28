# Vendored crate patches

`Cargo.toml` overrides three crates from `crates.io` via `[patch.crates-io]`.
Every local modification inside `patches/gpui` and `patches/blade-graphics` is
annotated with `PATCH gpui-demo:` so diffs can be located quickly when rebasing
onto newer upstream releases.

## `patches/gpui` (based on `gpui 0.2.2`)

- **On-demand frame scheduling (Wayland & core window loop)**
  - `src/platform.rs`, `src/window.rs`, `src/platform/linux/wayland/window.rs`:
    adds `PlatformWindow::frame_requester` so frames are requested via
    `wl_surface.frame` only when the window is dirty instead of continuously
    re-presenting for 1 s after every event. Also restores remembered window
    geometry when leaving fullscreen.
- **Stale swapchain recovery**
  - `src/platform/blade/blade_renderer.rs`: handles drivers reporting a stale
    swapchain without a resize event.
- **SVG default color inheritance**
  - `src/elements/svg.rs`: when an SVG has no explicit color, inherit the
    surrounding text color.
- **Windows cross-compilation & discrete GPU selection**
  - `build.rs`, `src/platform/windows/directx_renderer.rs`: allows building
    Windows targets from Linux without `fxc.exe` by falling back to runtime
    shader compilation.
  - `src/platform/windows/directx_devices.rs`: orders DXGI adapters by
    performance so laptops with hybrid graphics pick the discrete GPU first.
- **Upstream warning suppression**
  - `src/gpui.rs`: `#![allow(dead_code)]` for warnings in upstream code.

## `patches/blade-graphics`

- **Disable unused Vulkan ray tracing**
  - `src/vulkan/init.rs`: skips requesting ray tracing extensions/features
    (unused by GPUI), avoiding extra NVIDIA driver overhead/issues.
- **Stale swapchain reporting**
  - `src/vulkan/mod.rs`: returns `false` when the next swapchain image cannot
    be acquired (paired with the `blade_renderer.rs` patch above).
- **Upstream warning suppression**
  - `src/lib.rs`: `#![allow(mismatched_lifetime_syntaxes)]` for newer Rust
    toolchains.

## `patches/xattr` (based on `xattr 0.2.3`)

- Transitive dependency of `gpui 0.2.2` that fails to compile against recent
  `libc` versions. Can be dropped as soon as `gpui` is upgraded to a release
  using a newer `xattr`.
