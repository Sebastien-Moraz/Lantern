# Vendored crate patches

`Cargo.toml` overrides one crate from crates.io via `[patch.crates-io]`. Every local
modification is annotated with `PATCH lantern:`.

## `patches/gpui_renderer_d3d11` (based on 0.3.0, Windows only)

- **Interface above the video**: `src/directx_renderer.rs` creates the DirectComposition
  target with `topmost = true` (0.3.0 passes `false`; 0.2.2 passed `true`). mpv draws the
  video in a child window of the GPUI window (`src/mpv/video_window.rs`); with `false`,
  Windows composes GPUI *behind* that window and the player's controls are hidden.

GPUI offers no setting for this. When upgrading GPUI, copy the new version of the crate
and apply the change again, or drop the patch if upstream makes it configurable. The test
`the_windows_renderer_draws_above_the_video` fails if the patch is no longer applied.
