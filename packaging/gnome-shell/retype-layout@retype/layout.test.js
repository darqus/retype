// Run with: node --test packaging/gnome-shell/retype-layout@retype/layout.test.js
import assert from 'node:assert/strict';
import {test} from 'node:test';

import {xkbGroup} from './layout.js';

const source = (type, id) => ({type, id});

test('the group is the position among xkb sources', () => {
    const sources = {0: source('xkb', 'us'), 1: source('xkb', 'ru')};
    assert.equal(xkbGroup(sources, sources[0]), 0);
    assert.equal(xkbGroup(sources, sources[1]), 1);
});

test('ibus sources do not shift the group', () => {
    const sources = {
        0: source('xkb', 'us'),
        1: source('ibus', 'mozc'),
        2: source('xkb', 'ru'),
    };
    assert.equal(xkbGroup(sources, sources[2]), 1);
});

test('an ibus source has no xkb group', () => {
    const sources = {0: source('xkb', 'us'), 1: source('ibus', 'mozc')};
    assert.equal(xkbGroup(sources, sources[1]), -1);
});

test('missing or empty sources are unknown', () => {
    assert.equal(xkbGroup({}, null), -1);
    assert.equal(xkbGroup({}, source('xkb', 'us')), -1);
});

test('a fresh wrapper object for the same source still matches', () => {
    const sources = {0: source('xkb', 'us'), 1: source('xkb', 'ru')};
    assert.equal(xkbGroup(sources, source('xkb', 'ru')), 1);
    assert.equal(xkbGroup(sources, source('xkb', 'de')), -1);
});
