// Page de téléchargement du serveur : quel paquet proposer d'abord.
import assert from 'node:assert/strict';
import { createRequire } from 'node:module';
import test from 'node:test';

const { currentSystem, serverAddress, sortFiles } = createRequire(import.meta.url)('../../server/web/telecharger.js');

const files = ['android-aarch64-apk', 'android-x86_64-apk', 'linux-x86_64-deb', 'macos-aarch64-dmg', 'macos-x86_64-dmg',
  'windows-x86_64-exe', 'windows-x86_64-msi', 'freebsd-x86_64-pkg'].map((cle) => ({ cle, nom: `${cle}.paquet`, taille: 1 }));
const keys = (list) => list.map((f) => f.cle);

test('système reconnu', () => {
  assert.equal(currentSystem('Mozilla/5.0 (Windows NT 10.0; Win64; x64)', false), 'windows');
  assert.equal(currentSystem('Mozilla/5.0 (Linux; Android 14; Pixel 8)', true), 'android', 'Android se dit aussi Linux');
  assert.equal(currentSystem('Mozilla/5.0 (X11; Linux x86_64)', false), 'linux');
  assert.equal(currentSystem('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)', false), 'mac');
  assert.equal(currentSystem('Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7)', true), 'ios', 'iPad');
  assert.equal(currentSystem('curl/8', false), null);
});

test('le paquet de cet appareil d’abord, aucun oublié', () => {
  assert.deepEqual(keys(sortFiles(files, 'windows').mine), ['windows-x86_64-exe']);
  assert.deepEqual(keys(sortFiles(files, 'mac').mine), ['macos-aarch64-dmg', 'macos-x86_64-dmg']);
  for (const system of ['windows', 'mac', 'android', 'linux', 'ios', null]) {
    const { mine, others } = sortFiles(files, system);
    assert.equal(mine.length + others.length, files.length, String(system));
  }
  assert.equal(sortFiles(files, null).others.at(-1).cle, 'freebsd-x86_64-pkg');
});

test('adresse à saisir dans l’application', () => {
  assert.equal(serverAddress(new URL('https://relais.exemple:8443/telecharger')), 'relais.exemple:8443');
  assert.equal(serverAddress(new URL('https://relais.exemple/telecharger')), 'relais.exemple:443');
});
