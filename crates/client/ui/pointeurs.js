'use strict';

// Curseurs des autres contrôleurs, au-dessus de l'écran distant, chacun à sa
// couleur avec son nom. Commun à l'application et au client web du serveur ;
// un portail web peut aussi le reprendre tel quel.
//
// La scène doit être positionnée (`position: relative`, ou absolue) : les
// curseurs y sont placés en absolu, dans son contenu (elle peut défiler).

const SYNKEUS_POINTER_ARROW = 'M2 2v20.8l5.2-4.6 3.6 8.5 3.3-1.3-3.5-8.3H17z';

/**
 * stage : élément qui contient l'écran (et défile s'il est zoomé) ;
 * canvas : l'écran distant.
 */
function createSynkeusPointers(stage, canvas) {
  const layer = document.createElement('div');
  layer.className = 'sk-pointers';
  layer.style.cssText = 'position:absolute;left:0;top:0;width:0;height:0;pointer-events:none;z-index:2';
  stage.append(layer);
  /** numéro → { el, pointer } */
  const shown = new Map();

  // Sans attribut `style` ni HTML en ligne : compatible avec une politique
  // de sécurité du contenu stricte (styles posés par le CSSOM).
  function make() {
    const el = document.createElement('div');
    el.style.cssText = 'position:absolute;left:0;top:0;will-change:transform;transition:transform 60ms linear';
    const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    svg.setAttribute('width', '20');
    svg.setAttribute('height', '28');
    svg.setAttribute('viewBox', '0 0 20 28');
    svg.style.cssText = 'display:block;overflow:visible';
    const path = document.createElementNS('http://www.w3.org/2000/svg', 'path');
    path.setAttribute('d', SYNKEUS_POINTER_ARROW);
    path.setAttribute('stroke', '#1a1a1a');
    path.setAttribute('stroke-width', '1.6');
    path.setAttribute('stroke-linejoin', 'round');
    svg.append(path);
    const label = document.createElement('span');
    label.style.cssText = 'position:absolute;left:16px;top:20px;white-space:nowrap;font:600 11px/1.5 system-ui,sans-serif;'
      + 'padding:0 6px;border-radius:8px;color:#fff;box-shadow:0 1px 3px rgba(0,0,0,.35)';
    el.append(svg, label);
    layer.append(el);
    return { el, path, label, pointer: null };
  }

  function place(p) {
    const r = canvas.getBoundingClientRect();
    if (!p.pointer || !r.width || !canvas.width) {
      p.el.hidden = true;
      return;
    }
    const s = stage.getBoundingClientRect();
    const left = r.left - s.left + stage.scrollLeft + p.pointer[0] * r.width;
    const top = r.top - s.top + stage.scrollTop + p.pointer[1] * r.height;
    // La pointe de la flèche est en (2, 2).
    p.el.style.transform = `translate(${left - 2}px, ${top - 2}px)`;
    p.el.hidden = false;
    // Près du bord droit visible, le nom passe à gauche de la flèche.
    const right = stage.scrollLeft + Math.min(stage.clientWidth, s.width);
    const flip = left + 16 + p.label.offsetWidth > right && left - p.label.offsetWidth > stage.scrollLeft;
    p.label.style.left = flip ? `${-p.label.offsetWidth - 2}px` : '16px';
  }

  return {
    /** you : numéro de ce contrôleur (son curseur n'est pas dessiné) ; list : [{ id, name, color, pointer }]. */
    update(you, list) {
      const others = (list || []).filter((c) => c.id !== you);
      const ids = new Set(others.map((c) => c.id));
      for (const [id, p] of shown) {
        if (!ids.has(id)) {
          p.el.remove();
          shown.delete(id);
        }
      }
      for (const c of others) {
        let p = shown.get(c.id);
        if (!p) {
          p = make();
          shown.set(c.id, p);
        }
        const color = /^#[0-9a-f]{6}$/i.test(c.color) ? c.color : '#ff8a00';
        p.path.setAttribute('fill', color);
        p.label.style.background = color;
        p.label.textContent = c.name || String(c.id).replace(/\B(?=(\d{3})+(?!\d))/g, ' ');
        p.pointer = Array.isArray(c.pointer) ? c.pointer : null;
        place(p);
      }
    },
    /** L'écran a changé de taille ou de place (zoom, défilement). */
    refresh() {
      for (const p of shown.values()) place(p);
    },
    clear() {
      for (const p of shown.values()) p.el.remove();
      shown.clear();
    },
  };
}
