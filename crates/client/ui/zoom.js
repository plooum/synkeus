'use strict';

// Zoom de l'écran distant, commun à l'application et au client web du
// serveur ; un portail web peut aussi le reprendre tel quel.
//
// Le facteur est relatif à l'écran « ajusté » (entier dans la scène, sans
// agrandissement) : 1 = ajusté. Au-delà, le canevas déborde de la scène, qui
// défile (barres de défilement). La scène doit être en `overflow: auto` et le
// canevas centré par `margin: auto` (pas par le flex, qui rognerait le
// débordement à gauche et en haut).

const SYNKEUS_ZOOM_STEPS = [1, 1.25, 1.5, 2, 3, 4, 6, 8];

/**
 * stage : élément qui défile ; canvas : l'écran distant.
 * onChange(facteur) : appelé après chaque changement (libellé, curseur).
 */
function createSynkeusZoom(stage, canvas, onChange = () => {}) {
  let zoom = 1;

  // Échelle de l'écran ajusté : jamais plus grand que sa taille réelle.
  const fitScale = () => {
    if (!canvas.width || !canvas.height || !stage.clientWidth || !stage.clientHeight) return 1;
    return Math.min(stage.clientWidth / canvas.width, stage.clientHeight / canvas.height, 1);
  };
  // Au plus 4 fois l'écran ajusté, ou 2 fois la taille réelle si c'est plus.
  const maxZoom = () => Math.max(4, 2 / fitScale());

  function apply() {
    if (zoom === 1) {
      canvas.style.width = canvas.style.height = canvas.style.maxWidth = canvas.style.maxHeight = '';
      return;
    }
    const s = fitScale() * zoom;
    canvas.style.maxWidth = canvas.style.maxHeight = 'none';
    canvas.style.width = `${Math.round(canvas.width * s)}px`;
    canvas.style.height = `${Math.round(canvas.height * s)}px`;
  }

  // Zoome à z en gardant en place le point `at` (coordonnées de la fenêtre ;
  // par défaut le milieu de la scène).
  function set(z, at) {
    z = Math.max(1, Math.min(maxZoom(), z));
    if (Math.abs(z - 1) < 0.02) z = 1;
    if (z === zoom) return zoom;
    const view = stage.getBoundingClientRect();
    const p = at || { x: view.left + view.width / 2, y: view.top + view.height / 2 };
    const before = canvas.getBoundingClientRect();
    // Point de l'écran distant sous `p`, en fraction de l'image.
    const fx = before.width ? (p.x - before.left) / before.width : 0.5;
    const fy = before.height ? (p.y - before.top) / before.height : 0.5;
    zoom = z;
    apply();
    const after = canvas.getBoundingClientRect();
    stage.scrollLeft += after.left + fx * after.width - p.x;
    stage.scrollTop += after.top + fy * after.height - p.y;
    onChange(zoom);
    return zoom;
  }

  // step : -1 / +1 vers le cran précédent / suivant, 0 pour revenir à l'ajusté.
  function step(dir) {
    if (!dir) return set(1);
    const next = dir > 0
      ? SYNKEUS_ZOOM_STEPS.find((z) => z > zoom + 0.01) ?? maxZoom()
      : [...SYNKEUS_ZOOM_STEPS].reverse().find((z) => z < zoom - 0.01) ?? 1;
    return set(next);
  }

  // Taille de la scène ou de l'image changée : même facteur, nouvelles tailles.
  function refresh() {
    if (zoom > maxZoom()) zoom = maxZoom();
    apply();
    onChange(zoom);
  }

  new ResizeObserver(refresh).observe(stage);

  return {
    get: () => zoom,
    set,
    step,
    refresh,
    reset() {
      zoom = 1;
      apply();
      onChange(zoom);
    },
    /** Libellé du facteur : « Ajusté » ou un pourcentage de l'écran ajusté. */
    label: () => (zoom === 1 ? 'Ajusté' : `${Math.round(zoom * 100)} %`),
  };
}
