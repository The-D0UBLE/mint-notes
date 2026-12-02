# notes

Small markdown notes app with a Foam style graph, Rust + egui. Windows only.

    cargo build --release

Run `notes` from a terminal: it takes the place of the terminal window and gives it back on exit.

In the graph: double click empty space for a new note, right click for new folder / rename / move / delete,
drag a note with the right button onto another folder to move it. Renames and moves fix the links, deletes go to the recycle bin.
The `forces` panel in the graph corner sets how far notes sit apart and how much they sway when idle.

The preview (`ctrl+shift+v`) shows pictures next to the note, svg included.

## Licence

MIT, see `LICENSE`. The bundled JetBrains Mono Nerd Font in `assets/` has its own licence
(SIL Open Font License 1.1, see https://github.com/ryanoasis/nerd-fonts).
