# Retype Layout Bridge (GNOME Shell extension)

Retype reads the focused window's keyboard layout from
`$XDG_RUNTIME_DIR/retype-layout`. XWayland's XKB group can lag behind the
compositor, so this small extension writes the group that GNOME Shell actually
has active. Without it Retype falls back to GNOME's global `mru-sources`.

The file contains one number: the active layout's index among the `xkb` input
sources (the same index the X11 backend reports). It is removed when the
extension is disabled, and Retype then falls back again.

## Install

```sh
mkdir -p ~/.local/share/gnome-shell/extensions
cp -r packaging/gnome-shell/retype-layout@retype \
  ~/.local/share/gnome-shell/extensions/
gnome-extensions enable retype-layout@retype
```

On Wayland, log out and back in (or restart the Shell) before enabling it the
first time. Check with `retype --diagnose` or by watching the file:

```sh
cat "$XDG_RUNTIME_DIR/retype-layout"
```

## Test

The pure input-source logic is in `layout.js` and runs without GNOME Shell:

```sh
node --test packaging/gnome-shell/retype-layout@retype/layout.test.js
```

## Notes

- Uses GNOME Shell's internal input-source module, not a public API; a Shell
  update may require adjusting the imports in `extension.js`.
- Only XKB sources have an XKB group. When an IBus source (for example an IME)
  is active, the file is left as it was and Retype keeps its last known group.
