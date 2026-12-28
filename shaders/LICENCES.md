# Bundled GLSL Shaders

These files are embedded in the binary (see `build.rs`) and extracted on first
launch into `~/.local/share/lantern/shaders/`, where mpv loads them.

| Files | Author | License |
|---|---|---|
| `Anime4K_*.glsl` | bloc97 — https://github.com/bloc97/Anime4K | MIT |
| `FSRCNNX_x2_16-0-4-1.glsl` | igv — https://github.com/igv/FSRCNN-TensorFlow | LGPL-3.0 or later |
| `KrigBilateral.glsl` | igv — https://gist.github.com/igv/a015fc885d5c22e6891820ad89555637 | LGPL-3.0 or later |

The full license notice is included at the top of each file.
