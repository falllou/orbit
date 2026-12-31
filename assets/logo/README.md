The logo, drawn for this project: a small island that looks out above a wave.

- `logo.svg`: the drawing. `logo.png`: 64 pixels, for the settings window.
- `icon.res` (Microsoft linker) and `icon.o` (GNU linker): all the resources of the program, made from `icon.rc`: its name, the icon in 8 sizes from 16 to 256 pixels (`orbit.ico`) and `orbit.manifest`, needed by `src/wallpaper.rs`. `build.rs` links the right one, so a PC needs no resource compiler. A program has a single resource tree: a second `.rsrc` section elsewhere hides this one.

After a change, in this folder:
`x86_64-w64-mingw32-windres icon.rc -O res -o icon.res` and `x86_64-w64-mingw32-windres icon.rc -O coff -o icon.o`.
