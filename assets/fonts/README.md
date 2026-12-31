Fonts that come with the program, cut down to the signs it uses.

- `Geist-*.ttf`, `GeistMono-*.ttf`: npm package `geist` 1.10.0, SIL Open Font License (`Geist-LICENSE.txt`).
- `icons.ttf`: npm package `lucide-static` 1.96.0, ISC licence (`Lucide-LICENSE.txt`). `src/icons.rs` names its pictures.

To add a picture, cut the font again with `pyftsubset` and the code points of `font/codepoints.json`, after removing its `GSUB` table, which fontTools cannot read, then name it in `src/icons.rs`.
