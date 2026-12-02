# Changelog

## 1.0.1 - 2026-12-02

- licence text of the bundled font added (`assets/OFL.txt`)

## 1.0.0 - 2026-12-02

- the preview shows pictures: png, jpg, gif, bmp, webp and svg, as `![](pic.png)` or `![[pic.png]]`, looked up next to the note
- draw.io svgs (`.drawio.svg`) show with their labels
- the graph sways a little when idle
- `forces` panel in the graph corner with sliders for link distance, repel, pull together and idle movement, remembered in `%APPDATA%
otes\graph.txt`

## 0.2.0 - 2026-12-02

- double click empty space in the graph for a new note in that folder
- right click in the graph: new note, new folder, rename, move, delete
- drag a note with the right mouse button onto another folder's bubble to move it (asks first)
- renaming or moving a note updates the links that point to it
- delete goes to the recycle bin
- `r` (or `ctrl+r` while typing) re-reads the folders and lays the graph out again
- the graph settles again by itself after a note is added, moved or deleted

## 0.1.0 - 2026-11-30

- markdown notes in a folder, rendered with egui
- graph view of the links, grouped per directory
- swaps places with the terminal window it was started from

