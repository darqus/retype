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

- `Info.plist` using `LSUIElement` (menu bar agent, no Dock icon) and
  `packaging/macos/retype.icns`
- the `retype-mac` binary
- a Developer ID signature when `RETYPE_CODESIGN_IDENTITY` is set, otherwise an
  ad-hoc signature

Build environment variables:

- `RETYPE_UNIVERSAL=auto|0|1` — `1` builds both `aarch64-apple-darwin` and
  `x86_64-apple-darwin` and joins them with `lipo`; `auto` does this when both
  targets are installed; `0` builds the host target only.
- `RETYPE_CODESIGN_IDENTITY` — Developer ID Application identity. When it is
  unset or `-`, the script uses `codesign --sign -`.
- `RETYPE_VERSION` — overrides the version copied from `Cargo.toml`.

Packaging helpers:

```sh
./packaging/macos/package-dmg.sh
# dist/Retype-<version>-macos-universal.dmg and .zip (or -arm64 / -x86_64)

./packaging/macos/notarize.sh dist/Retype.app
./packaging/macos/notarize.sh dist/Retype-0.1.4-macos-universal.dmg

./packaging/macos/install.sh [dist/Retype.app]
# /Applications/Retype.app, or ~/Applications/Retype.app without write access

./packaging/macos/uninstall.sh [--purge-data] [--keep-app] [--app=<path>]
# Stops the agent, removes the LaunchAgent, removes Retype.app, and only removes
# user data with --purge-data.
```

Notarization reads either `RETYPE_NOTARY_KEYCHAIN_PROFILE` or
`RETYPE_NOTARY_APPLE_ID`, `RETYPE_NOTARY_TEAM_ID`, and `RETYPE_NOTARY_PASSWORD`.

The first launch needs **Accessibility**, **Input Monitoring**, and event
posting permissions in System Settings → Privacy & Security. `retype-mac
--diagnose` and Settings → Troubleshooting report the current state.

`packaging/macos/uninstall.sh` removes the LaunchAgent
`~/Library/LaunchAgents/com.retype.agent.plist`; without it, dragging the app
to the Trash leaves the login job pointing at a missing executable. With
`--purge-data` it also removes `~/Library/Application Support/Retype`,
`~/Library/Caches/retype`, and legacy `~/.cache/retype`.

## Versioning

The version comes from `Cargo.toml` (`workspace.package.version`).
`packaging/macos/make-app.sh` copies it into the app's `Info.plist` version
fields (`RETYPE_VERSION` overrides it).

## Releasing

Pushing a tag `v<version>` runs `.github/workflows/release.yml`:

- **Linux** runs formatting, Clippy, and workspace tests, builds
  `retype_<version>_amd64.deb` with `packaging/linux/build-deb.sh`, and signs
  `update-linux-x86_64.txt`.
- **Windows** checks and builds `retype-app-windows`, compiles
  `packaging/windows/retype.iss` with Inno Setup into
  `retype-<version>-setup.exe`, and signs `update-windows-x86_64.txt`.
- **macOS** checks and tests the workspace, builds a universal `Retype.app`
  (arm64 + x86_64), optionally imports a Developer ID certificate and
  notarizes the app, packages `Retype-<version>-macos-universal.dmg` and `.zip`,
  and signs both `update-macos-aarch64.txt` and `update-macos-x86_64.txt`.
  Optional repository secrets: `MACOS_CERTIFICATE` (base64 `.p12`),
  `MACOS_CERTIFICATE_PASSWORD`, `MACOS_SIGN_IDENTITY`, and either
  `MACOS_NOTARY_KEYCHAIN_PROFILE` or `MACOS_NOTARY_APPLE_ID` +
  `MACOS_NOTARY_TEAM_ID` + `MACOS_NOTARY_PASSWORD`. Without them the build is
  ad-hoc signed and not notarized.
- **Release** collects every artifact and manifest and publishes them on the
  GitHub Release for that tag.

The tag must match the `Cargo.toml` version (`v0.1.0` for `0.1.0`); the Linux
job fails otherwise.

Required repository secret:

- `RETYPE_UPDATE_SIGNING_KEY` — contents of the private Ed25519 key file
  produced by `retype update keygen` (hex PKCS#8). The matching public key is
  embedded in `crates/retype-update/src/manifest.rs` as `PUBLIC_KEY`; the key
  is never committed. To rotate the key: generate a new one, put it in this
  secret, and replace `PUBLIC_KEY` with the printed public key.

Optional repository secret:

- `RETYPE_UPDATE_KEY` — overrides `PUBLIC_KEY` at build time if you want to
  sign with a key without changing the source. When unset the embedded key is
  used.

A manifest can also be produced locally after building a package:

```sh
scripts/release-manifest.sh \
  linux-x86_64 0.1.0 \
  https://github.com/darqus/retype/releases/download/v0.1.0/retype_0.1.0_amd64.deb \
  target/deb/retype_0.1.0_amd64.deb \
  ~/.config/retype/update-signing.key \
  dist/update-linux-x86_64.txt \
  target/release/retype
```

The script hashes the package with `sha256sum`/`shasum`/`openssl`, writes the
unsigned `version`/`url`/`sha256` manifest to a private temporary file, and
signs it with the release binary (`update sign`).

## Update manifests

Each target publishes its own signed manifest on GitHub Releases:

- `update-linux-x86_64.txt`
- `update-windows-x86_64.txt`
- `update-macos-aarch64.txt` and `update-macos-x86_64.txt` (both point at the
  universal macOS zip)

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
