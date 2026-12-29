'use strict';

// Page de téléchargement des applications : ce que le serveur distribue déjà
// pour les mises à jour, après le mot de passe des clients.

const $ = (id) => document.getElementById(id);

// Paquets du catalogue, dans l'ordre d'affichage.
const FILES = {
  'windows-x86_64-exe': {
    system: 'windows', name: 'Windows', detail: 'installateur .exe',
    help: 'Si Windows affiche un avertissement : « Informations complémentaires », puis « Exécuter quand même ».',
  },
  'windows-x86_64-msi': { system: 'windows', name: 'Windows, version .msi', detail: 'pour une installation en nombre', extra: true },
  'macos-aarch64-dmg': {
    system: 'mac', name: 'Mac à puce Apple', detail: 'M1 et suivantes',
    help: 'Au premier lancement, macOS bloque l’application : « Réglages Système », « Confidentialité et sécurité », puis « Ouvrir quand même ».',
  },
  'macos-x86_64-dmg': {
    system: 'mac', name: 'Mac Intel', detail: 'menu Pomme, « À propos de ce Mac » pour vérifier',
    help: 'Au premier lancement, macOS bloque l’application : « Réglages Système », « Confidentialité et sécurité », puis « Ouvrir quand même ».',
  },
  'android-aarch64-apk': {
    system: 'android', name: 'Android', detail: 'Android 10 ou plus récent',
    help: 'Ouvrez le fichier téléchargé, puis acceptez l’installation depuis votre navigateur quand Android le demande.',
  },
  'android-x86_64-apk': { system: 'android', name: 'Android, processeur Intel', detail: 'émulateurs et appareils rares', extra: true },
  'linux-x86_64-deb': { system: 'linux', name: 'Debian, Ubuntu, Mint', detail: 'paquet .deb' },
  'linux-x86_64-rpm': { system: 'linux', name: 'Fedora, openSUSE', detail: 'paquet .rpm' },
  'linux-x86_64-appimage': { system: 'linux', name: 'Autres Linux', detail: 'AppImage, à rendre exécutable après le téléchargement' },
};
const SYSTEMS = { windows: 'Windows', mac: 'Mac', android: 'Android', linux: 'Linux' };

// Un iPad se présente comme un Mac, l'écran tactile en plus.
function currentSystem(agent, touch) {
  if (/iPhone|iPad|iPod/.test(agent) || (/Macintosh/.test(agent) && touch)) return 'ios';
  if (/Android/.test(agent)) return 'android';
  if (/Windows/.test(agent)) return 'windows';
  if (/Macintosh/.test(agent)) return 'mac';
  return /Linux|X11/.test(agent) ? 'linux' : null;
}

function size(bytes) {
  return `${Math.max(1, Math.round(bytes / 1e6))} Mo`;
}

// L'application prend le port 8443 quand l'adresse n'en donne pas : le port
// habituel de https doit donc être écrit.
function serverAddress(url) {
  return url.port || url.protocol !== 'https:' ? url.host : `${url.hostname}:443`;
}

// Sépare les paquets de cet appareil des autres ; ceux d'un système inconnu de
// cette page restent proposés.
function sortFiles(files, system) {
  const known = files.map((f) => ({ ...f, about: FILES[f.cle] || { name: f.nom, detail: f.cle } }));
  const order = Object.keys(FILES);
  const rank = (f) => (order.includes(f.cle) ? order.indexOf(f.cle) : order.length);
  known.sort((a, b) => rank(a) - rank(b));
  const mine = known.filter((f) => system && f.about.system === system && !f.about.extra);
  return { mine, others: known.filter((f) => !mine.includes(f)) };
}

function node(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text !== undefined) n.textContent = text;
  return n;
}

function row(f, primary) {
  const li = node('li');
  const main = node('div', 'pw-main');
  main.append(node('strong', '', f.about.name), node('span', 'muted', `${f.about.detail} · ${size(f.taille)}`));
  const a = node('a', `btn ${primary ? 'btn-primary' : 'btn-ghost btn-small'}`, 'Télécharger');
  a.href = `maj/${encodeURIComponent(f.nom)}`;
  a.download = f.nom;
  a.setAttribute('aria-label', `Télécharger, ${f.about.name}`);
  li.append(main, a);
  return li;
}

function show(view) {
  for (const id of ['login', 'empty', 'downloads']) $(id).hidden = id !== view;
}

// `typed` : la page a demandé le mot de passe, que l'application demandera aussi.
function render(catalog, typed) {
  if (!catalog.fichiers.length) return show('empty');
  const system = currentSystem(navigator.userAgent, navigator.maxTouchPoints > 1);
  const { mine, others } = sortFiles(catalog.fichiers, system);
  $('version').textContent = `version ${catalog.version}`;
  $('mine-title').textContent = mine.length ? `SynKeus pour ${SYSTEMS[system]}` : 'Télécharger SynKeus';
  const help = mine.map((f) => f.about.help).find(Boolean);
  $('mine-note').textContent = system === 'ios'
    ? 'SynKeus n’existe pas encore pour iPhone et iPad. Voici les applications pour les autres appareils.'
    : help || (mine.length ? '' : 'Choisissez votre système ci-dessous.');
  $('mine-note').hidden = !$('mine-note').textContent;
  $('mine-files').replaceChildren(...mine.map((f) => row(f, true)));
  $('other-files').replaceChildren(...others.map((f) => row(f, false)));
  $('others').hidden = !others.length;
  $('address-note').textContent = `Saisissez cette adresse de serveur${typed ? ', et le même mot de passe' : ''} :`;
  $('address').textContent = serverAddress(location);
  show('downloads');
}

async function load(password) {
  const r = await fetch('api/telechargements', password === undefined ? { cache: 'no-store' } : {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ mot_de_passe: password }),
  });
  const data = await r.json().catch(() => ({}));
  if (r.ok) return data;
  const text = data.erreur || 'connexion impossible';
  throw new Error(`${text.charAt(0).toUpperCase()}${text.slice(1)}.`);
}

function start() {
  $('login-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    $('login-error').hidden = true;
    $('login-button').disabled = true;
    try {
      render(await load($('password').value), true);
      $('password').value = '';
    } catch (err) {
      $('login-error').textContent = err instanceof TypeError ? 'Serveur injoignable.' : err.message;
      $('login-error').hidden = false;
    }
    $('login-button').disabled = false;
  });
  $('copy').addEventListener('click', async () => {
    await navigator.clipboard.writeText($('address').textContent);
    $('copy').textContent = 'Copié';
    setTimeout(() => { $('copy').textContent = 'Copier'; }, 2000);
  });
  // Sans mot de passe à saisir : administrateur connecté, ou serveur ouvert.
  load().then((catalog) => render(catalog, false), () => {
    show('login');
    $('password').focus();
  });
}

if (typeof document !== 'undefined') start();
if (typeof module !== 'undefined') module.exports = { FILES, currentSystem, serverAddress, sortFiles };
