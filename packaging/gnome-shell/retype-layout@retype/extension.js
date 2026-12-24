// Bridge GNOME Shell's active keyboard layout to Retype.
//
// Retype reads $XDG_RUNTIME_DIR/retype-layout to know the focused window's
// XKB group exactly, because XWayland's group can lag behind the compositor.
// The file holds the group index among the XKB input sources (the same index
// the X11 backend reports), or is absent when the layout is unknown.
//
// This uses GNOME Shell's internal input-source module. It is not a public
// API, so a Shell update may require adjusting the imports below.

import GLib from 'gi://GLib';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as Keyboard from 'resource:///org/gnome/shell/ui/status/keyboard.js';

import {xkbGroup} from './layout.js';

export default class RetypeLayoutExtension extends Extension {
    enable() {
        this._manager = Keyboard.getInputSourceManager();
        this._path = GLib.build_filenamev([
            GLib.get_user_runtime_dir(),
            'retype-layout',
        ]);
        this._focusPath = GLib.build_filenamev([
            GLib.get_user_runtime_dir(),
            'retype-focus',
        ]);
        this._titleWindow = null;
        this._titleHandler = 0;
        this._heartbeatId = 0;
        this._currentHandler = this._manager.connect(
            'current-source-changed',
            () => this._write());
        this._sourcesHandler = this._manager.connect(
            'sources-changed',
            () => this._write());
        // The focused window can change without a source change when
        // per-window sources are off; rewrite so the file is never stale.
        this._focusHandler = global.display.connect(
            'notify::focus-window',
            () => {
                this._write();
                this._writeFocus();
            });
        this._write();
        this._writeFocus();
        // Heartbeat keeps the layout file fresh while the extension is alive,
        // so Retype can ignore a file left behind by a crashed shell.
        this._heartbeatId = GLib.timeout_add_seconds(
            GLib.PRIORITY_DEFAULT,
            5,
            () => {
                this._write();
                return GLib.SOURCE_CONTINUE;
            });
    }

    disable() {
        if (this._heartbeatId) {
            GLib.Source.remove(this._heartbeatId);
            this._heartbeatId = 0;
        }
        if (this._manager) {
            this._manager.disconnect(this._currentHandler);
            this._manager.disconnect(this._sourcesHandler);
            this._manager = null;
        }
        if (this._focusHandler) {
            global.display.disconnect(this._focusHandler);
            this._focusHandler = 0;
        }
        if (this._titleWindow && this._titleHandler) {
            this._titleWindow.disconnect(this._titleHandler);
            this._titleWindow = null;
            this._titleHandler = 0;
        }
        for (const path of [this._path, this._focusPath]) {
            if (!path)
                continue;
            try {
                GLib.unlink(path);
            } catch {
                // Already gone.
            }
        }
        this._path = null;
        this._focusPath = null;
    }

    /// Publish the focused window's identity for the daemon.
    ///
    /// Wayland gives no foreground window to a normal client, so the layout
    /// extension is the only exact source. The daemon resolves the executable
    /// from the pid itself.
    _writeFocus() {
        if (!this._focusPath)
            return;
        const window = global.display.focus_window;
        if (!window) {
            GLib.file_set_contents(this._focusPath, 'app=\npid=0\nid=0\ntitle=\n');
            return;
        }
        if (this._titleWindow !== window) {
            if (this._titleWindow && this._titleHandler)
                this._titleWindow.disconnect(this._titleHandler);
            this._titleWindow = window;
            this._titleHandler = window.connect(
                'notify::title',
                () => this._writeFocus());
        }
        const app = window.get_wm_class() || '';
        const pid = window.get_pid() || 0;
        const id = window.get_id ? window.get_id() : 0;
        const title = (window.get_title() || '').replaceAll('\n', ' ');
        try {
            GLib.file_set_contents(
                this._focusPath,
                `app=${app}\npid=${pid}\nid=${id}\ntitle=${title}\n`);
        } catch (error) {
            logError(error, 'retype-layout: cannot write the focus file');
        }
    }

    _write() {
        const source = this._manager.currentSource;
        if (!source)
            return;
        // Only XKB sources get an XKB group; IBus sources do not shift it.
        const group = xkbGroup(this._manager.inputSources, source);
        if (group < 0)
            return;
        try {
            GLib.file_set_contents(this._path, `${group}\n`);
        } catch (error) {
            logError(error, 'retype-layout: cannot write the layout file');
        }
    }
}
