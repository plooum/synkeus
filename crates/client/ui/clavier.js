// Clavier du contrôleur, commun à l'application et au navigateur : traduit
// les touches de cet ordinateur pour l'ordinateur distant. Chaque touche part
// avec son caractère (`key`, selon la disposition locale) et sa touche
// physique (`code`), qui la désigne au relâchement.
//
// - Mac → Windows ou Linux : Commande devient Ctrl (⌘C copie). Dans l'autre
//   sens, Ctrl (gauche) devient Commande et la touche Windows devient Ctrl.
// - AltGr sous Windows arrive précédé d'un faux Ctrl : il est annulé, sinon
//   « @ » serait lu Ctrl+@ à l'autre bout.
// - Option, sur un Mac, sert surtout à écrire (« @ », « { », « € »…) : elle
//   n'est transmise (Alt) qu'avec une touche qui n'écrit rien, un clic, ou
//   seule.
// - Un Mac ne signale pas le relâchement d'une touche pressée avec Commande :
//   elle est relâchée aussitôt.

'use strict';

const LOCAL_MAC = /^(mac|iphone|ipad)/i.test(navigator.platform);

class RemoteKeyboard {
  /** `send` reçoit les messages `{ type: 'key', key, code, down }`. */
  constructor(send, localMac = LOCAL_MAC) {
    this.send = send;
    this.localMac = localMac;
    this.remote = '';
    this.pressed = new Map(); // code → touche envoyée
    this.heldAlt = new Map(); // Option enfoncée, pas encore transmise
  }

  /** Système de l'ordinateur distant (« macos », « windows », « linux », ou vide). */
  setRemote(os) {
    this.remote = os || '';
  }

  event(e, down) {
    if (down) this.down(e);
    else this.up(e);
  }

  down(e) {
    const { key, code } = e;
    if (key === 'AltGraph') {
      this.altGraph = true;
      this.release('ControlLeft');
      return;
    }
    if (this.altGraph && code === 'ControlLeft') return;
    const tap = this.localMac && e.metaKey && !MODIFIERS.has(key);
    // La répétition automatique est produite par l'ordinateur distant.
    if (e.repeat && !tap) return;
    if (this.localMac && key === 'Alt') {
      this.heldAlt.set(code, 'Alt');
      return;
    }
    const writes = (key === 'Dead' || ([...key].length === 1 && key !== ' ')) && !e.ctrlKey && !e.metaKey;
    if (!writes && !MODIFIERS.has(key)) this.sendAlt();
    this.press(this.translate(key, code), code);
    if (tap) this.release(code);
  }

  up(e) {
    if (e.key === 'AltGraph' || e.code === 'AltRight') this.altGraph = false;
    // Option seule : ouvre les menus sous Windows.
    if (this.heldAlt.delete(e.code) && !this.altUsed) this.press('Alt', e.code);
    if (!this.heldAlt.size) this.altUsed = false;
    this.release(e.code);
  }

  /** Transmet Option (Alt) si elle est enfoncée : touche ou clic à venir. */
  sendAlt() {
    for (const [code, key] of this.heldAlt) this.press(key, code);
    this.heldAlt.clear();
  }

  translate(key, code) {
    if (!this.remote) return key;
    const remoteMac = this.remote === 'macos';
    if (this.localMac && !remoteMac) return key === 'Meta' ? 'Control' : key;
    if (!this.localMac && remoteMac) {
      if (key === 'Control' && code !== 'ControlRight') return 'Meta';
      if (key === 'Meta') return 'Control';
    }
    return key;
  }

  press(key, code) {
    if (this.heldAlt.size) this.altUsed = true;
    this.pressed.set(code, key);
    this.send({ type: 'key', key, code, down: true });
  }

  release(code) {
    const key = this.pressed.get(code);
    if (key === undefined) return;
    this.pressed.delete(code);
    this.send({ type: 'key', key, code, down: false });
  }

  /** Rien ne doit rester enfoncé quand la fenêtre perd le focus. */
  releaseAll() {
    for (const code of [...this.pressed.keys()]) this.release(code);
    this.reset();
  }

  /** Nouvelle session, ou fin : oublie tout, sans rien envoyer. */
  reset() {
    this.pressed.clear();
    this.heldAlt.clear();
    this.altUsed = false;
    this.altGraph = false;
  }

  /** Ctrl+Alt+Suppr, que le système local garde pour lui. */
  secureAttention() {
    this.releaseAll();
    const keys = [['Control', 'ControlLeft'], ['Alt', 'AltLeft'], ['Delete', 'Delete']];
    for (const [key, code] of keys) this.press(key, code);
    for (const [, code] of keys.reverse()) this.release(code);
  }
}

const MODIFIERS = new Set(['Shift', 'Control', 'Alt', 'AltGraph', 'Meta', 'OS', 'CapsLock', 'Fn']);
