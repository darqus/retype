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

## Update manifests

Each target publishes its own signed manifest on GitHub Releases:

- `update-linux-x86_64.txt`
- `update-windows-x86_64.txt`
- `update-macos-aarch64.txt`

The names use Rust's `std::env::consts::OS` and `ARCH`, matching the default URL
`https://github.com/darqus/retype/releases/latest/download/update-<os>-<arch>.txt`.
Upload the manifest as a release asset so the `latest/download/` redirect works.
A user can override the location with `update-url` (URL or local path).

Manifest format (`signature` must be the last line; unknown keys are rejected):

```text
version = 0.2.0
url = https://github.com/darqus/retype/releases/download/v0.2.0/retype_0.2.0_amd64.deb
sha256 = <lowercase or uppercase hex SHA-256 of that file>
signature = <hex Ed25519 signature of every byte before the signature line>
```

Signing key workflow (release maintainer machine):

```sh
# Once: generate a private key (hex PKCS#8, chmod 0600 on Unix) and print the public key.
cargo run --release -p retype-app -- update keygen ~/.config/retype/update-signing.key

# Embed the public key into release builds (or set `update-key` in a fork).
RETYPE_UPDATE_KEY=<public key hex> cargo build --release -p retype-app

# For each package/target: write version/url/sha256, then sign.
retype update sign manifest.txt ~/.config/retype/update-signing.key \
  > update-linux-x86_64.txt
```

The private key parser also accepts the 83-byte PKCS#8 document produced by
earlier `ring`-based builds and a raw 32-byte seed, so existing keys keep
working. `RETYPE_UPDATE_KEY` is tracked by `crates/retype-update/build.rs`; its
precedence is `update-key` setting → `RETYPE_UPDATE_KEY` → built-in project key.

Runtime behavior:

- Checks are off by default (`update-check = false` → zero network requests,
  including manual checks and downloads).
- When enabled, checks run once at startup and on explicit request only (no
  periodic timer).
- Downloads happen only after an explicit click/command and require a valid
  manifest signature; the package is fetched to `<data dir>/updates/` via a
  `.part` file, SHA-256-compared with the signed manifest, and renamed into
  place. Retype never installs or executes the package.
- Linux packages declare a dependency on `curl`; Windows uses `curl.exe`; macOS
  uses the system `/usr/bin/curl`. All invocations restrict protocols to
  `http,https`, set connect/total timeouts, and cap response/package sizes.
