// Pure input-source helpers for the Retype layout bridge.
//
// Kept apart from extension.js so they can be tested without GNOME Shell.

export const INPUT_SOURCE_TYPE_XKB = 'xkb';

/**
 * XKB group index of the current input source.
 *
 * Only XKB sources have an XKB group, so IBus sources must not shift the
 * index. Returns -1 when the current source has no group.
 *
 * @param {object} sources input sources indexed like gsettings' `sources`
 * @param {object|null} current the active input source
 * @returns {number}
 */
export function xkbGroup(sources, current) {
    if (!current)
        return -1;
    const xkb = Object.keys(sources)
        .sort((a, b) => a - b)
        .map(index => sources[index])
        .filter(source => source.type === INPUT_SOURCE_TYPE_XKB);
    return xkb.indexOf(current);
}
