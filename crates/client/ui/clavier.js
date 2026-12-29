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
// - Accent circonflexe, tréma… : le navigateur compose « ê » dans un champ
//   invisible (`composes`), et c'est la lettre obtenue qui part (`text`).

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
    this.syncShift(e);
    if (down) this.down(e);
    else this.up(e);
  }

  /** Événement du navigateur, à transmettre ou à laisser au champ invisible. */
  handle(e, down) {
    e.stopPropagation();
    if (down && this.composes(e)) {
      this.syncShift(e);
      return;
    }
    // « Unidentified » : clavier d'un téléphone, lu par tactile.js.
    if (keyName(e) === 'Unidentified') return;
    e.preventDefault();
    this.event(e, down);
  }

  /** Place le champ invisible dans `stage`, et lui donne son focus. */
  attach(stage) {
    const field = document.createElement('textarea');
    field.tabIndex = -1;
    field.spellcheck = false;
    for (const name of ['autocapitalize', 'autocorrect', 'autocomplete']) field.setAttribute(name, 'off');
    field.ariaLabel = "Clavier de l'ordinateur distant";
    field.style.cssText = 'position:absolute;left:0;top:0;width:1px;height:1px;padding:0;border:0;opacity:0;resize:none;pointer-events:none';
    const take = () => {
      this.text(field.value);
      field.value = '';
    };
    field.addEventListener('input', (e) => e.isComposing || take());
    // Certains moteurs n'envoient plus rien après la fin de la composition.
    field.addEventListener('compositionend', () => setTimeout(take));
    stage.append(field);
    stage.addEventListener('focus', () => field.focus({ preventScroll: true }));
  }

  /** Touche à laisser au champ invisible : accent, ou lettre qui le suit. */
  composes(e) {
    return e.key === 'Dead' || e.isComposing || e.keyCode === 229;
  }

  /** Texte composé par le champ invisible. */
  text(text) {
    for (const key of text) {
      this.send({ type: 'key', key, code: 'Text', down: true });
      this.send({ type: 'key', key, code: 'Text', down: false });
    }
  }

  /** Chrome ne signale pas toujours Maj relâchée pendant une composition. */
  syncShift(e) {
    if (e.shiftKey !== false || e.key === 'Shift') return;
    for (const [code, key] of [...this.pressed]) if (key === 'Shift') this.release(code);
  }

  down(e) {
    const { code } = e;
    const key = keyName(e);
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

// Sous Linux, Maj change le nom de deux touches : Alt devient « Meta », et Tab
// n'en a plus dans l'application.
function keyName({ key, code, shiftKey }) {
  if (key === 'Meta' && shiftKey && /^Alt/.test(code)) return 'Alt';
  return key === 'Unidentified' && code === 'Tab' ? 'Tab' : key;
}

const MODIFIERS = new Set(['Shift', 'Control', 'Alt', 'AltGraph', 'Meta', 'OS', 'CapsLock', 'Fn']);
