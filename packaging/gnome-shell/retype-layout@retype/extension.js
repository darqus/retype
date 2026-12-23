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
            () => this._write());
        this._write();
    }

    disable() {
        if (this._manager) {
            this._manager.disconnect(this._currentHandler);
            this._manager.disconnect(this._sourcesHandler);
            this._manager = null;
        }
        if (this._focusHandler) {
            global.display.disconnect(this._focusHandler);
            this._focusHandler = 0;
        }
        if (this._path) {
            try {
                GLib.unlink(this._path);
            } catch {
                // Already gone.
            }
            this._path = null;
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
