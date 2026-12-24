// `#grand,rrggbb,nom` : flèche agrandie (Windows), à la couleur du
// contrôleur, avec son nom (encodé pour l'adresse) dessous.
const [size, color, name] = location.hash.slice(1).split(',');
if (size === 'grand') document.documentElement.classList.add('grand');
if (/^[0-9a-f]{6}$/i.test(color || '')) document.documentElement.style.setProperty('--couleur', `#${color}`);
if (name) {
  try {
    document.getElementById('nom').textContent = decodeURIComponent(name);
  } catch {
    // Nom mal encodé : la flèche seule.
  }
}

// Appelé par l'application à chaque clic du contrôleur.
function pulse() {
  const arrow = document.getElementById('arrow');
  arrow.classList.remove('pulse');
  void arrow.getBoundingClientRect(); // relance l'animation
  arrow.classList.add('pulse');
}
