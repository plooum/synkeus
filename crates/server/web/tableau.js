'use strict';

// Tableau de bord du serveur SynKeus (administration) : appareils en ligne,
// demandes et sessions, mis à jour en direct par le WebSocket /api/live, et
// mots de passe des clients.

const $ = (id) => document.getElementById(id);
let state = null; // dernier état reçu du serveur
let access = null; // mots de passe des clients
let socket = null;
let retry = 0;

function formatId(id) {
  const digits = String(id || '').replace(/\D/g, '');
  let out = '';
  for (let i = 0; i < digits.length; i++) {
    if (i > 0 && (digits.length - i) % 3 === 0) out += ' ';
    out += digits[i];
  }
  return out;
}

function duration(since) {
  let s = Math.max(0, Math.floor(Date.now() / 1000 - since));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 48) return `${h} h ${String(m % 60).padStart(2, '0')}`;
  return `${Math.floor(h / 24)} j`;
}

function node(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text !== undefined) n.textContent = text;
  return n;
}

// « Nom 123 456 789 » (le nom seulement si l'appareil en annonce un).
function who(id) {
  const d = state && state.devices.find((x) => x.id === id);
  const span = node('span', 'who');
  if (d && d.name) {
    span.append(node('strong', '', d.name), ' ', node('span', 'id', formatId(id)));
  } else {
    span.append(node('strong', '', formatId(id)));
  }
  return span;
}

function sinceCell(since) {
  const el = node('span', 'since');
  el.dataset.since = since;
  el.textContent = duration(since);
  return el;
}

function activity(id) {
  const s = state.sessions.find((x) => x.viewer === id || x.host === id);
  if (s) {
    const viewer = s.viewer === id;
    const tag = node('span', viewer ? 'tag' : 'tag host', viewer ? 'Contrôle ' : 'Contrôlé par ');
    tag.append(who(viewer ? s.host : s.viewer));
    return tag;
  }
  const r = state.requests.find((x) => x.from === id || x.target === id);
  if (r) {
    const asking = r.from === id;
    const tag = node('span', 'tag wait', asking ? 'Demande à ' : 'Sollicité par ');
    tag.append(who(asking ? r.target : r.from));
    return tag;
  }
  return node('span', 'tag idle', 'Libre');
}

function render() {
  if (!state) return;
  $('n-online').textContent = state.devices.length;
  $('n-sessions').textContent = state.sessions.length;
  $('n-requests').textContent = state.requests.length;
  $('n-known').textContent = state.known;

  const sessions = $('sessions');
  sessions.replaceChildren(...state.sessions.map((s) => {
    const li = node('li');
    li.append(node('span', 'live-dot'), who(s.viewer), node('span', 'arrow', 'contrôle'), who(s.host), sinceCell(s.since));
    return li;
  }));
  $('no-sessions').hidden = state.sessions.length > 0;

  const requests = $('requests');
  requests.replaceChildren(...state.requests.map((r) => {
    const li = node('li');
    li.append(node('span', 'wait-dot'), who(r.from), node('span', 'arrow', 'demande à prendre la main sur'), who(r.target), sinceCell(r.since));
    return li;
  }));
  $('requests-card').hidden = state.requests.length === 0;

  $('devices').replaceChildren(...state.devices.map((d) => {
    const tr = node('tr');
    const name = node('td');
    name.append(who(d.id));
    const act = node('td');
    act.append(activity(d.id));
    const since = node('td', 'num');
    since.append(sinceCell(d.since));
    const take = node('td');
    // Le client web ne fait que contrôler : pas de prise en main sur lui.
    if (!String(d.version).startsWith('web')) {
      const a = node('a', 'btn btn-ghost btn-take', 'Prendre la main');
      a.href = `controle.html#${d.id}`;
      a.target = '_blank';
      a.rel = 'noopener';
      take.append(a);
    }
    tr.append(name, act, node('td', 'access', d.acces || '—'), node('td', 'num', d.version), node('td', 'num', d.addr), since, take);
    return tr;
  }));
  $('no-devices').hidden = state.devices.length > 0;
  renderAccess();
}

// ---------------------------------------------------------------- mots de passe

function date(secs) {
  return new Date(secs * 1000).toLocaleDateString('fr-FR', { day: 'numeric', month: 'short', year: 'numeric' });
}

function online(id) {
  return state ? state.devices.filter((d) => d.acces_id === id).length : 0;
}

function accessRow(title, details, button) {
  const li = node('li');
  const main = node('div', 'pw-main');
  main.append(node('strong', '', title), node('span', 'muted', details.filter(Boolean).join(' · ')));
  li.append(main);
  if (button) li.append(button);
  return li;
}

function renderAccess() {
  if (!access) return;
  $('open-warning').hidden = !access.ouvert;
  const rows = [];
  if (access.fichier) {
    const n = state ? state.devices.filter((d) => d.acces === 'Fichier de configuration').length : 0;
    rows.push(accessRow('Fichier de configuration', [
      'défini par password dans synkeus-server.toml',
      n ? `${n} en ligne` : '',
    ]));
  }
  for (const p of access.mots_de_passe) {
    const n = online(p.id);
    const del = node('button', 'btn btn-ghost btn-small btn-delete', 'Supprimer');
    del.type = 'button';
    del.title = n ? `Supprime ce mot de passe et déconnecte ${n} appareil(s).` : 'Supprime ce mot de passe.';
    del.addEventListener('click', () => askRemove(p));
    rows.push(accessRow(p.nom, [
      `créé le ${date(p.cree)}`,
      p.dernier_usage ? `dernière connexion le ${date(p.dernier_usage)}` : 'jamais utilisé',
      n ? `${n} en ligne` : '',
    ], del));
  }
  $('passwords').replaceChildren(...rows);
  $('passwords').hidden = rows.length === 0;

  const deleted = access.supprimes || [];
  $('pw-deleted').replaceChildren(...deleted.map((p) => {
    const back = node('button', 'btn btn-ghost btn-small', 'Rétablir');
    back.type = 'button';
    back.addEventListener('click', () => changeAccess('retablir', p.id));
    return accessRow(p.nom, [`supprimé le ${date(p.supprime)}`, `récupérable jusqu'au ${date(p.expire)}`], back);
  }));
  $('pw-deleted-box').hidden = deleted.length === 0;
}

async function loadAccess() {
  const r = await fetch('api/acces', { cache: 'no-store' });
  if (!r.ok) return;
  access = await r.json();
  renderAccess();
}

async function post(path, body) {
  const r = await fetch(path, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  const data = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(data.erreur || 'requête refusée');
  return data;
}

function capitalize(text) {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

// Supprime ou rétablit un mot de passe.
async function changeAccess(action, id) {
  $('pw-error').hidden = true;
  try {
    await post(`api/acces/${action}`, { id });
  } catch (e) {
    $('pw-error').textContent = `${capitalize(e.message)}.`;
    $('pw-error').hidden = false;
  }
  await loadAccess();
}

// La suppression se confirme dans une fenêtre qui nomme le mot de passe. Son
// bouton ne répond qu'après un instant : un double-clic ne supprime rien.
const CONFIRM_DELAY = 1000;
let removing = null; // mot de passe à supprimer
let confirmTimer = 0;

function askRemove(p) {
  removing = p;
  const n = online(p.id);
  $('pw-delete-name').textContent = `« ${p.nom} »`;
  $('pw-delete-online').textContent = `${n} appareil(s) en ligne avec ce mot de passe : déconnexion immédiate.`;
  $('pw-delete-online').hidden = n === 0;
  $('pw-delete-last').hidden = access.fichier || access.mots_de_passe.length > 1;
  $('pw-delete-ok').disabled = true;
  clearTimeout(confirmTimer);
  confirmTimer = setTimeout(() => { $('pw-delete-ok').disabled = false; }, CONFIRM_DELAY);
  $('pw-delete').showModal();
}

$('pw-delete').addEventListener('close', () => {
  clearTimeout(confirmTimer);
  removing = null;
});
$('pw-delete-cancel').addEventListener('click', () => $('pw-delete').close());
$('pw-delete-ok').addEventListener('click', () => {
  const p = removing;
  $('pw-delete').close();
  if (p) changeAccess('supprimer', p.id);
});

$('pw-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  $('pw-error').hidden = true;
  try {
    const data = await post('api/acces', { nom: $('pw-name').value, mot_de_passe: $('pw-value').value });
    $('pw-created-name').textContent = `« ${data.acces.nom} »`;
    $('pw-created-value').textContent = data.mot_de_passe;
    $('pw-created').hidden = false;
    $('pw-name').value = '';
    $('pw-value').value = '';
  } catch (err) {
    $('pw-error').textContent = `${capitalize(err.message)}.`;
    $('pw-error').hidden = false;
  }
  await loadAccess();
});
$('pw-copy').addEventListener('click', async () => {
  await navigator.clipboard.writeText($('pw-created-value').textContent);
  $('pw-copy').textContent = 'Copié';
  setTimeout(() => { $('pw-copy').textContent = 'Copier'; }, 2000);
});
$('pw-hide').addEventListener('click', () => {
  $('pw-created').hidden = true;
  $('pw-created-value').textContent = '';
});

// Les durées avancent toutes seules entre deux mises à jour.
setInterval(() => {
  for (const el of document.querySelectorAll('[data-since]')) el.textContent = duration(Number(el.dataset.since));
}, 1000);

function setLive(ok) {
  $('live').hidden = false;
  $('live').classList.toggle('wait', !ok);
  $('live-text').textContent = ok ? 'En direct' : 'Reconnexion…';
}

function show(view) {
  $('login').hidden = view !== 'login';
  $('disabled').hidden = view !== 'disabled';
  $('board').hidden = view !== 'board';
  $('logout').hidden = view !== 'board';
  if (view !== 'board') $('live').hidden = true;
}

function connectLive() {
  const url = `${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/live`;
  socket = new WebSocket(url);
  socket.onopen = () => {
    retry = 0;
    setLive(true);
  };
  socket.onmessage = (e) => {
    const data = JSON.parse(e.data);
    if (data.erreur) {
      socket.onclose = null;
      socket.close();
      show('login');
      return;
    }
    state = data;
    render();
  };
  socket.onclose = () => {
    setLive(false);
    retry = Math.min(retry + 1, 5);
    setTimeout(connectLive, retry * 1000);
  };
}

async function start() {
  const r = await fetch('api/session', { cache: 'no-store' });
  const s = await r.json();
  $('version').textContent = `serveur ${s.version}`;
  if (!s.active) return show('disabled');
  if (!s.connecte) return show('login');
  show('board');
  connectLive();
  loadAccess();
}

$('login-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const err = $('login-error');
  err.hidden = true;
  const r = await fetch('api/connexion', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ mot_de_passe: $('password').value }),
  });
  if (!r.ok) {
    const body = await r.json().catch(() => ({}));
    err.textContent = body.erreur ? body.erreur.charAt(0).toUpperCase() + body.erreur.slice(1) + '.' : 'Connexion impossible.';
    err.hidden = false;
    return;
  }
  $('password').value = '';
  show('board');
  connectLive();
  loadAccess();
});

$('copy-link').addEventListener('click', async () => {
  await navigator.clipboard.writeText(new URL('telecharger', location.href).href);
  $('copy-link').textContent = 'Lien copié';
  setTimeout(() => { $('copy-link').textContent = 'Copier le lien de téléchargement'; }, 2000);
});

$('logout').addEventListener('click', async () => {
  if (socket) {
    socket.onclose = null;
    socket.close();
  }
  await fetch('api/deconnexion', { method: 'POST' });
  state = null;
  access = null;
  $('pw-created').hidden = true;
  $('pw-created-value').textContent = '';
  show('login');
});

start().catch(() => show('login'));
