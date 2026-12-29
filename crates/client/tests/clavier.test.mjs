// Traduction du clavier (ui/clavier.js) : `node --test crates/client/tests/*.mjs`.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';

const source = readFileSync(new URL('../ui/clavier.js', import.meta.url), 'utf8');
const RemoteKeyboard = new Function('navigator', `${source}; return RemoteKeyboard;`)({ platform: '' });

/** Joue des touches et renvoie ce qui part : « +touche » ou « -touche ». */
function play(localMac, remote, events) {
  const sent = [];
  const kb = new RemoteKeyboard((m) => sent.push((m.down ? '+' : '-') + m.key), localMac);
  kb.setRemote(remote);
  for (const [down, key, code, more] of events) kb.event({ key, code, ...more }, down === '+');
  assert.equal(kb.pressed.size, 0, 'une touche reste enfoncée');
  return sent.join(' ');
}

test('touches simples et répétition', () => {
  assert.equal(
    play(false, 'windows', [['+', 'a', 'KeyQ'], ['+', 'a', 'KeyQ', { repeat: true }], ['-', 'a', 'KeyQ']]),
    '+a -a',
  );
  // Majuscule relâchée avant la lettre : c'est la touche pressée qui est relâchée.
  assert.equal(
    play(false, 'windows', [['+', 'Shift', 'ShiftLeft'], ['+', 'A', 'KeyQ'], ['-', 'Shift', 'ShiftLeft'], ['-', 'a', 'KeyQ']]),
    '+Shift +A -Shift -A',
  );
});

test('AltGr sous Windows : le faux Ctrl est annulé', () => {
  const events = [
    ['+', 'Control', 'ControlLeft', { ctrlKey: true }],
    ['+', 'AltGraph', 'AltRight', { ctrlKey: true }],
    ['+', '@', 'Digit0', { ctrlKey: true, altKey: true }],
    ['-', '@', 'Digit0', { ctrlKey: true, altKey: true }],
    ['-', 'Control', 'ControlLeft'],
    ['-', 'AltGraph', 'AltRight'],
  ];
  assert.equal(play(false, 'linux', events), '+Control -Control +@ -@');
  assert.equal(play(false, 'macos', events), '+Meta -Meta +@ -@');
});

test('Mac vers Windows : Commande devient Ctrl, relâchée aussitôt', () => {
  const events = [
    ['+', 'Meta', 'MetaLeft', { metaKey: true }],
    ['+', 'c', 'KeyC', { metaKey: true }],
    ['-', 'Meta', 'MetaLeft'],
  ];
  assert.equal(play(true, 'windows', events), '+Control +c -c -Control');
  assert.equal(play(true, 'macos', events), '+Meta +c -c -Meta');
  // Hôte d'une version précédente, au système inconnu : rien n'est traduit.
  assert.equal(play(true, '', events), '+Meta +c -c -Meta');
});

test('Windows vers Mac : Ctrl devient Commande', () => {
  const press = (key, code) => [['+', key, code], ['-', key, code]];
  assert.equal(play(false, 'macos', press('Control', 'ControlLeft')), '+Meta -Meta');
  assert.equal(play(false, 'macos', press('Control', 'ControlRight')), '+Control -Control');
  assert.equal(play(false, 'macos', press('Meta', 'MetaLeft')), '+Control -Control');
});

test('Option sur un Mac : caractère, ou Alt', () => {
  const option = (...inner) => [['+', 'Alt', 'AltLeft', { altKey: true }], ...inner, ['-', 'Alt', 'AltLeft']];
  const press = (key, code) => [['+', key, code, { altKey: true }], ['-', key, code, { altKey: true }]];
  assert.equal(play(true, 'windows', option(...press('{', 'Digit5'))), '+{ -{');
  assert.equal(play(true, 'windows', option(...press('F4', 'F4'))), '+Alt +F4 -F4 -Alt');
  assert.equal(play(true, 'windows', option()), '+Alt -Alt');
  // Un caractère, puis une touche qui n'écrit rien.
  assert.equal(play(true, 'windows', option(...press('{', 'Digit5'), ...press('Tab', 'Tab'))), '+{ -{ +Alt +Tab -Tab -Alt');
});

test('Linux : Maj+Alt et Maj+Tab', () => {
  const shift = (key, code) => [
    ['+', 'Shift', 'ShiftLeft', { shiftKey: true }],
    ['+', key, code, { shiftKey: true }], ['-', key, code, { shiftKey: true }],
    ['-', 'Shift', 'ShiftLeft', { shiftKey: false }],
  ];
  assert.equal(play(false, 'linux', shift('Meta', 'AltLeft')), '+Shift +Alt -Alt -Shift');
  assert.equal(play(false, 'linux', shift('Meta', 'MetaLeft')), '+Shift +Meta -Meta -Shift');
  assert.equal(play(false, 'linux', shift('Unidentified', 'Tab')), '+Shift +Tab -Tab -Shift');
});

test('Accents composés, et Maj dont le relâchement manque', () => {
  const sent = [];
  const kb = new RemoteKeyboard((m) => sent.push((m.down ? '+' : '-') + m.key), false);
  kb.event({ key: 'Shift', code: 'ShiftLeft', shiftKey: true }, true);
  assert.ok(kb.composes({ key: 'Dead' }) && kb.composes({ key: 'Process', keyCode: 229 }));
  assert.ok(!kb.composes({ key: 'e', keyCode: 69, isComposing: false }));
  kb.syncShift({ key: 'Process', shiftKey: false });
  kb.text('ë');
  assert.equal(sent.join(' '), '+Shift -Shift +ë -ë');
});

test('Ctrl+Alt+Suppr', () => {
  const sent = [];
  const kb = new RemoteKeyboard((m) => sent.push((m.down ? '+' : '-') + m.key), false);
  kb.setRemote('windows');
  kb.secureAttention();
  assert.equal(sent.join(' '), '+Control +Alt +Delete -Delete -Alt -Control');
});
