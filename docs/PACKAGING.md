# Packaging

The binaries are plain Rust executables. These templates add the platform
metadata each OS expects.

## Linux

```sh
cargo build --release -p retype-app

install -Dm755 target/release/retype ~/.local/bin/retype
install -Dm644 packaging/linux/retype.desktop ~/.local/share/applications/retype.desktop
install -Dm644 packaging/linux/retype.svg \
  ~/.local/share/icons/hicolor/scalable/apps/retype.svg
install -Dm644 packaging/linux/retype.1 \
  ~/.local/share/man/man1/retype.1
```

The desktop entry launches the agent. Autostart is managed separately by
`retype --autostart-enable`.

A Debian package can be built from the same files:

```sh
packaging/linux/build-deb.sh
# or reuse an existing binary:
RETYPE_BINARY=target/release/retype packaging/linux/build-deb.sh
```

It writes `target/deb/retype_<version>_<arch>.deb` with `/usr/bin/retype`,
the desktop entry, and the icon. `RETYPE_OUT`, `RETYPE_VERSION`, and
`RETYPE_ARCH` override the defaults.

`packaging/linux/retype.service` is a systemd user unit that supervises the
daemon (`Restart=on-failure`, bounded to five restarts in five minutes). The
packages install it but never enable it; a user who wants a supervised daemon
runs:

```sh
systemctl --user daemon-reload
systemctl --user enable --now retype.service
```

On a Wayland session where Retype needs the exact per-window layout,
`packaging/gnome-shell/retype-layout@retype` is a GNOME Shell extension that
writes the active group to `$XDG_RUNTIME_DIR/retype-layout`; see its README.
Without it Retype falls back to GNOME's global `mru-sources`.

For Wayland input access, ship
`packaging/linux/70-retype-input.rules` or the helper script
`packaging/linux/retype-input-access.sh`. The user must run it explicitly;
it installs a udev rule granting keylogger-level access to the seat user.
`retype-input-access.sh uninstall` (or `retype input-access revoke`) removes
the rule again.

## Windows

Build on Windows:

```powershell
cargo build --release -p retype-app-windows
```

The executable is `target\release\retype-win.exe`. Embed
`packaging/windows/retype.manifest` with your installer or resource compiler
(for example `mt.exe` or a `build.rs` using `winres`). The manifest:

- requests `asInvoker` (elevation is optional, not required)
- declares per-monitor DPI awareness

Registering the login entry is handled by `retype-win --autostart-enable`.

`packaging/windows/retype.iss` builds an Inno Setup installer with an optional
autostart task:

```powershell
iscc /DAppVersion=0.1.0 packaging\windows\retype.iss
```

The installer is unsigned; signing with `signtool` is a release step that needs
a certificate.

## macOS

Build on macOS:

```sh
./packaging/macos/make-app.sh
```

This produces `dist/Retype.app` with:

- `Info.plist` using `LSUIElement` (menu bar agent, no Dock icon)
- the `retype-mac` binary
- an ad-hoc code signature when `codesign` is available

For distribution, sign with a Developer ID certificate and notarize.

The first launch needs **Accessibility** and **Input Monitoring** permissions
in System Settings → Privacy & Security. `retype-mac --diagnose` reports the
current state.

## Versioning

The version comes from `Cargo.toml` (`workspace.package.version`). Update the
macOS `Info.plist` version fields when releasing.
