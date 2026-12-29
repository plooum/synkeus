'use strict';

// Écran tactile : pilotage de l'écran distant au doigt, comme sur un pavé
// tactile, et barre du bas (zoom, clavier du téléphone, touches). Tout arrive
// à l'écran distant comme des événements de souris et de molette.

const TOUCH = matchMedia('(pointer: coarse)').matches;

const TOUCH_CURSOR = '<svg viewBox="0 0 16 24" width="20" height="30" aria-hidden="true"><path d="M1.5 1.5v18l4.6-4.4 3.2 7.4 3-1.3-3.2-7.3h6.4z" fill="#fff" stroke="#111" stroke-width="1.5" stroke-linejoin="round"/></svg>';
const TOUCH_HELP = `<b>Gestes</b><ul>
  <li><b>Glisser</b> : déplace le curseur, comme sur un pavé tactile.</li>
  <li><b>Toucher</b> : clic gauche ; <b>deux touchers</b> : double clic.</li>
  <li><b>Toucher à deux doigts</b> : clic droit.</li>
  <li><b>Appui long</b>, puis glisser : glisser-déposer.</li>
  <li><b>Deux doigts qui glissent</b> : défilement.</li>
  <li><b>Pincer</b> : zoom ; le pourcentage revient à l'écran entier.</li>
  <li><b>Zoomé</b> : le curseur poussé contre un bord déplace la vue.</li></ul>`;

/**
 * Pavé tactile posé sur `box`, qui contient la scène `stage` (elle défile
 * quand l'écran est zoomé) et l'écran distant `canvas`.
 */
function createTouchPad(box, stage, canvas, zoomer) {
  const SPEED = 1.5; // déplacement du curseur pour celui du doigt
  const SLOP = 10; // en dessous, le doigt n'a pas bougé
  const TAP_MS = 250;
  const HOLD_MS = 400;

  const pad = document.createElement('div');
  pad.className = 'touch-pad';
  const cursor = document.createElement('div');
  cursor.className = 'touch-cursor';
  cursor.innerHTML = TOUCH_CURSOR;
  pad.append(cursor);
  box.append(pad);

  let cx = null; // curseur, dans le pavé
  let cy = null;
  let held = false; // bouton gauche tenu (appui long)
  let driven = false; // le curseur a déjà déplacé le pointeur distant
  const rect = () => pad.getBoundingClientRect();
  const place = () => { cursor.style.transform = `translate(${cx}px, ${cy}px)`; };
  const clamp = (x, y) => {
    const r = rect();
    cx = Math.max(0, Math.min(r.width - 1, x));
    cy = Math.max(0, Math.min(r.height - 1, y));
    place();
  };
  const fire = (type, buttons = 0, button = 0) => {
    const r = rect();
    if (type === 'mousemove') driven = true;
    // PointerEvent garde les fractions de pixel, que MouseEvent coupe : une
    // fois l'écran réduit, un pixel d'ici en vaut plusieurs là-bas.
    canvas.dispatchEvent(new PointerEvent(type, {
      clientX: r.left + cx, clientY: r.top + cy, buttons, button, bubbles: true,
    }));
  };
  const moved = () => fire('mousemove', held ? 1 : 0);
  const wheel = (dx, dy) => {
    const r = rect();
    canvas.dispatchEvent(new WheelEvent('wheel', {
      clientX: r.left + cx, clientY: r.top + cy, deltaX: dx, deltaY: dy, bubbles: true, cancelable: true,
    }));
  };
  const click = (button, buttons) => {
    moved();
    fire('mousedown', buttons, button);
    fire('mouseup', 0, button);
  };

  // L'image a bougé sous le curseur (zoom, rotation) : le pointeur distant suit.
  let syncFrame = 0;
  const sync = () => {
    if (driven) syncFrame ||= requestAnimationFrame(() => { syncFrame = 0; moved(); });
  };
  new ResizeObserver(() => {
    const r = rect();
    if (!r.width) return;
    if (cx === null) clamp(r.width / 2, r.height / 2);
    else clamp(cx, cy);
    sync();
  }).observe(pad);

  const moveBy = (dx, dy) => {
    const [wx, wy] = [cx + dx * SPEED, cy + dy * SPEED];
    clamp(wx, wy);
    if (zoomer.get() !== 1) {
      stage.scrollLeft += wx - cx;
      stage.scrollTop += wy - cy;
    }
    moved();
  };

  // Pincement : une mise à jour par image affichée.
  let pinch = null;
  let pinchFrame = 0;
  const pinchTo = (dist, mid) => {
    Object.assign(pinch, { dist, mid });
    pinchFrame ||= requestAnimationFrame(() => {
      pinchFrame = 0;
      if (!pinch) return;
      zoomer.set(pinch.zoom * pinch.dist / pinch.from, pinch.mid);
      sync();
    });
  };

  const fingers = new Map(); // pointerId → { sx, sy, x, y }
  let slid = false; // un doigt a bougé
  let two = false; // geste à deux doigts
  let spent = false; // geste terminé : le doigt resté posé ne fait rien
  let mode = ''; // deux doigts : « scroll » ou « pinch »
  let downAt = 0;
  let holdTimer = 0;
  const release = () => {
    clearTimeout(holdTimer);
    if (!held) return;
    held = false;
    cursor.classList.remove('holding');
    fire('mouseup');
  };
  const reset = () => {
    release();
    fingers.clear();
    slid = two = spent = false;
    mode = '';
    pinch = null;
  };

  // Une vraie souris ou un stylet, sur un appareil tactile : position directe.
  const direct = (e) => e.pointerType !== 'touch';
  const point = (e) => {
    const r = rect();
    clamp(e.clientX - r.left, e.clientY - r.top);
  };

  pad.addEventListener('pointerdown', (e) => {
    pad.setPointerCapture(e.pointerId);
    if (direct(e)) {
      point(e);
      fire('mousedown', e.buttons, e.button);
      return;
    }
    clearTimeout(holdTimer);
    if (!fingers.size) slid = two = spent = false;
    fingers.set(e.pointerId, { sx: e.clientX, sy: e.clientY, x: e.clientX, y: e.clientY });
    if (fingers.size === 1) {
      downAt = performance.now();
      holdTimer = setTimeout(() => {
        if (slid || fingers.size !== 1) return;
        held = true;
        cursor.classList.add('holding');
        moved();
        fire('mousedown', 1);
      }, HOLD_MS);
    } else if (fingers.size === 2 && !held) {
      downAt = performance.now();
      two = true;
      mode = '';
      pinch = null;
    } else {
      spent = true;
    }
  });

  pad.addEventListener('pointermove', (e) => {
    if (direct(e)) {
      point(e);
      fire('mousemove', e.buttons);
      return;
    }
    const f = fingers.get(e.pointerId);
    if (!f || spent) return;
    const [dx, dy] = [e.clientX - f.x, e.clientY - f.y];
    if (fingers.size === 1) {
      if (!held && !slid) {
        if (Math.hypot(e.clientX - f.sx, e.clientY - f.sy) <= SLOP) return;
        slid = true;
        clearTimeout(holdTimer);
      }
      moveBy(dx, dy);
      Object.assign(f, { x: e.clientX, y: e.clientY });
      return;
    }
    if (!two || fingers.size !== 2) return;
    Object.assign(f, { x: e.clientX, y: e.clientY });
    const [a, b] = [...fingers.values()];
    const dist = Math.hypot(a.x - b.x, a.y - b.y);
    const mid = { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 };
    if (!mode) {
      // Écarter ou glisser : ce qui dépasse le seuil en premier.
      const spread = Math.abs(dist - Math.hypot(a.sx - b.sx, a.sy - b.sy));
      const slide = Math.hypot(mid.x - (a.sx + b.sx) / 2, mid.y - (a.sy + b.sy) / 2);
      if (Math.max(spread, slide) <= SLOP) return;
      slid = true;
      mode = spread > slide ? 'pinch' : 'scroll';
      if (mode === 'pinch') pinch = { from: dist, zoom: zoomer.get() };
    } else if (mode === 'pinch') {
      pinchTo(dist, mid);
    } else {
      // Chaque doigt compte pour moitié ; le contenu suit les doigts.
      wheel(-dx, -dy);
    }
  });

  const lift = (e) => {
    if (direct(e)) {
      fire('mouseup', e.buttons, Math.max(0, e.button));
      return;
    }
    if (!fingers.has(e.pointerId)) return;
    if (e.type === 'pointercancel') {
      reset();
      return;
    }
    // Fin d'un geste rapide, absente du dernier déplacement.
    if (slid && !spent && fingers.size === 1) {
      const f = fingers.get(e.pointerId);
      moveBy(e.clientX - f.x, e.clientY - f.y);
    }
    const tap = !slid && !spent && performance.now() - downAt < TAP_MS;
    if (fingers.size > 1) {
      if (two && tap) click(2, 2);
      two = false;
      spent = true;
      mode = '';
      pinch = null;
      fingers.delete(e.pointerId);
      return;
    }
    if (tap && !held) click(0, 1);
    reset();
  };
  pad.addEventListener('pointerup', lift);
  pad.addEventListener('pointercancel', lift);
  pad.addEventListener('contextmenu', (e) => e.preventDefault());
  // Le clavier du téléphone reste ouvert : son champ garde le focus.
  pad.addEventListener('mousedown', (e) => e.preventDefault());
  pad.addEventListener('wheel', (e) => {
    e.preventDefault();
    wheel(e.deltaX, e.deltaY);
  }, { passive: false });

  return { sync, reset };
}

/**
 * Barre du bas. `keys` : `{ down(key), up(key), char(c) }`, avec les noms de
 * `KeyboardEvent.key`.
 */
function createTouchBar(bar, pad, zoomer, keys) {
  const row = document.createElement('div');
  row.className = 'touch-keys';
  const help = document.createElement('div');
  help.className = 'touch-help';
  help.innerHTML = TOUCH_HELP;
  help.hidden = true;
  bar.append(help, row);

  const add = (label, title, onClick) => {
    const b = document.createElement('button');
    b.type = 'button';
    b.className = 'btn btn-ghost touch-key';
    b.textContent = label;
    b.title = b.ariaLabel = title;
    b.addEventListener('click', () => onClick(b));
    row.append(b);
    return b;
  };
  const press = (b, on) => b.setAttribute('aria-pressed', String(on));

  // Ctrl et Alt s'appliquent à la touche suivante, d'où qu'elle vienne.
  const sticky = new Map();
  const modifier = (label, name) => {
    const b = add(label, `${label} pour la prochaine touche`, () => {
      if (!sticky.delete(name)) sticky.set(name, b);
      press(b, sticky.has(name));
    });
    press(b, false);
    return b;
  };
  const send = (action) => {
    const held = [...sticky];
    sticky.clear();
    for (const [name] of held) keys.down(name);
    action();
    for (const [name, b] of held.reverse()) {
      keys.up(name);
      press(b, false);
    }
  };
  const tap = (name) => send(() => {
    keys.down(name);
    keys.up(name);
  });

  // Champ invisible qui ouvre le clavier du téléphone. Le texte est lu en
  // comparant sa valeur à la précédente : sous Android, les touches n'arrivent
  // pas une à une. Il n'est jamais vide, pour que l'effacement se voie aussi.
  const BASE = ' '.repeat(20);
  const field = document.createElement('textarea');
  field.className = 'touch-field';
  field.value = BASE;
  for (const name of ['autocapitalize', 'autocorrect', 'autocomplete']) field.setAttribute(name, 'off');
  field.spellcheck = false;
  field.ariaLabel = 'Saisie au clavier du téléphone';
  bar.append(field);
  let last = BASE;
  const recenter = () => {
    if (field.value.length > 2 * BASE.length || field.value.length < BASE.length / 2) field.value = last = BASE;
  };
  field.addEventListener('input', (e) => {
    const now = field.value;
    let same = 0;
    while (same < now.length && same < last.length && now[same] === last[same]) same++;
    for (let n = last.length - same; n > 0; n--) tap('Backspace');
    for (const c of now.slice(same)) {
      if (c === '\n') tap('Enter');
      else send(() => keys.char(c));
    }
    last = now;
    if (!e.isComposing) recenter();
  });
  field.addEventListener('compositionend', recenter);

  const zoom = (dir) => {
    zoomer.step(dir);
    pad.sync();
  };
  add('−', 'Dézoomer', () => zoom(-1));
  const fit = add('Ajusté', "Revenir à l'écran entier", () => zoom(0));
  fit.classList.add('zoom-fit');
  add('+', 'Zoomer', () => zoom(1));
  // Android peut fermer son clavier sans que le champ perde le focus : seule la
  // hauteur restante dit s'il est ouvert.
  const typing = () => visualViewport.height < 0.75 * screen.height;
  const keyboard = add('Clavier', 'Ouvrir ou fermer le clavier du téléphone', () => {
    const open = document.activeElement === field && typing();
    field.blur();
    if (!open) field.focus();
  });
  press(keyboard, false);
  visualViewport.addEventListener('resize', () => press(keyboard, document.activeElement === field && typing()));
  // Téléphone contrôlé : ses boutons ; ordinateur : les touches utiles.
  const phone = [['◁', 'GoBack', 'Retour'], ['○', 'GoHome', 'Accueil'], ['□', 'AppSwitch', 'Applications récentes']]
    .map(([label, name, title]) => add(label, title, () => tap(name)));
  const computer = [
    ...[['Échap', 'Escape'], ['Tab', 'Tab']].map(([label, name]) => add(label, label, () => tap(name))),
    modifier('Ctrl', 'Control'),
    modifier('Alt', 'Alt'),
  ];
  for (const [label, name, title] of [
    ['←', 'ArrowLeft', 'Flèche gauche'], ['↑', 'ArrowUp', 'Flèche haut'],
    ['↓', 'ArrowDown', 'Flèche bas'], ['→', 'ArrowRight', 'Flèche droite'],
  ]) add(label, title, () => tap(name));
  const helpButton = add('?', 'Aide sur les gestes', () => {
    help.hidden = !help.hidden;
    press(helpButton, !help.hidden);
  });
  row.addEventListener('mousedown', (e) => e.preventDefault()); // le clavier reste ouvert

  return {
    showZoom() {
      fit.textContent = zoomer.label();
    },
    setRemote(os) {
      for (const b of phone) b.hidden = os !== 'android';
      for (const b of computer) b.hidden = os === 'android';
    },
    close() {
      field.blur();
      help.hidden = true;
      press(helpButton, false);
      for (const b of sticky.values()) press(b, false);
      sticky.clear();
      pad.reset();
    },
  };
}
