'use strict';

const { invoke, Channel } = window.__TAURI__.core;
const { listen } = window.__TAURI__.event;
const appWindow = window.__TAURI__.window.getCurrentWindow();
const appWebview = window.__TAURI__.webview.getCurrentWebview();
const $ = (id) => document.getElementById(id);

const state = {
  status: 'disconnected',
  statusMessage: null,
  retrying: false,
  myId: null,
  session: null, // { role: 'host' | 'viewer', peer_id }
  outgoing: null, // numéro demandé, en attente de réponse
  outgoingSas: null, // code de sécurité de la demande, une fois le chiffrement négocié
  hasUnattendedPassword: false,
  panelOpen: false, // tiroir « Discussion et fichiers » du contrôleur
  unread: 0,
  book: { groups: [], contacts: [] }, // carnet d'adresses
  serverConfigured: false, // une adresse de serveur est enregistrée
  unattended: false, // accès sans surveillance activé
  serviceInstalled: false, // service système installé
};

// Sur un téléphone, ni zone de notification, ni service, ni glisser-déposer ;
// ses autorisations sont celles d'Android.
const ANDROID = /android/i.test(navigator.userAgent);
const MAC = /macintosh/i.test(navigator.userAgent);
if (ANDROID) {
  for (const id of ['hide-cursors-row', 'services', 'tray-prefs', 'drop-text', 'viewer-fullscreen']) $(id).hidden = true;
  const texts = {
    'permissions-title': 'Être contrôlé',
    'permissions-text': "Pour qu'on puisse vous aider sur ce téléphone. Pour seulement aider quelqu'un, c'est inutile.",
    'perm-screen-title': "Partage de l'écran",
    'perm-input-title': 'Contrôle (service d\'accessibilité)',
    'host-what': 'ce téléphone',
    'permissions-note-text': 'Pour être aidé, autorisez d\'abord SynKeus à contrôler ce téléphone.',
  };
  for (const [id, text] of Object.entries(texts)) $(id).textContent = text;
}

// ---------------------------------------------------------------- utilitaires

function formatId(id) {
  const digits = String(id || '').replace(/\D/g, '');
  let out = '';
  for (let i = 0; i < digits.length; i++) {
    if (i > 0 && (digits.length - i) % 3 === 0) out += ' ';
    out += digits[i];
  }
  return out;
}

function digitsOf(id) {
  return String(id || '').replace(/\D/g, '');
}

function contactOf(id) {
  const digits = digitsOf(id);
  return state.book.contacts.find((c) => c.id === digits);
}

// « Nom (123 456 789) » : alias du carnet, sinon nom annoncé, sinon numéro.
function peerLabel(id, name) {
  const c = contactOf(id);
  const shown = (c && c.alias) || name || (c && c.name);
  return shown ? `${shown} (${formatId(id)})` : formatId(id);
}

function formatSize(bytes) {
  const units = ['octets', 'Ko', 'Mo', 'Go', 'To'];
  let value = bytes;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit++;
  }
  const digits = unit === 0 || value >= 100 ? 0 : 1;
  return `${value.toLocaleString('fr-FR', { maximumFractionDigits: digits })} ${units[unit]}`;
}

function timeNow() {
  return new Date().toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' });
}

function toast(message, kind = 'info', ms = 6000) {
  const el = document.createElement('div');
  // Pas la classe `info` telle quelle : c'est celle des boutons d'aide « i ».
  el.className = kind === 'error' ? 'toast error' : 'toast';
  el.textContent = message;
  $('toasts').append(el);
  setTimeout(() => el.remove(), ms);
}

async function call(cmd, args) {
  try {
    return await invoke(cmd, args);
  } catch (e) {
    toast(String(e), 'error');
    throw e;
  }
}

// ---------------------------------------------------------------- affichage

const STATUS_LABELS = {
  disconnected: ['Déconnecté', 'pill-off'],
  connecting: ['Connexion…', 'pill-wait'],
  connected: ['Connecté', 'pill-on'],
  error: ['Erreur', 'pill-error'],
};

function render() {
  const { status } = state;
  let [label, cls] = STATUS_LABELS[status] || STATUS_LABELS.disconnected;
  if (status === 'error' && state.retrying) [label, cls] = ['Reconnexion…', 'pill-wait'];
  $('status-pill').className = `pill ${cls}`;
  $('status-text').textContent = label;

  const active = status === 'connected' || status === 'connecting' || (status === 'error' && state.retrying);
  // Pendant les nouveaux essais, l'adresse corrigée peut être validée tout de suite.
  $('server-connect').hidden = status === 'connected' || status === 'connecting';
  $('server-connect').textContent = status === 'error' ? 'Réessayer' : 'Se connecter';
  $('server-disconnect').hidden = !active;
  renderServerBox();

  const connected = status === 'connected' && state.myId;
  $('my-id').textContent = connected ? formatId(state.myId) : '— — —';
  $('copy-id').disabled = !connected;
  $('remote-connect').disabled = !connected || !!state.outgoing || !!state.session;
  updateIntro();
  $('access-note').textContent = state.unattended ? 'Sans surveillance' : 'Acceptation manuelle';
  $('access-note').classList.toggle('unattended', state.unattended);
  setTip($('access-note'), state.unattended
    ? 'Une demande avec le bon mot de passe d\'accès est acceptée sans vous.'
    : 'Rien ne se passe sans votre accord : chaque demande s\'affiche ici.');
  $('door-go').classList.toggle('door-off', !connected);
  setTip($('door-go-text'), connected
    ? 'Saisissez le numéro qu\'on vous a donné.'
    : 'Possible une fois le serveur connecté.');

  $('remote-form').hidden = !!state.outgoing;
  $('pending').hidden = !state.outgoing;
  $('pending-id').textContent = peerLabel(state.outgoing);
  for (const b of document.querySelectorAll('.book-connect')) {
    b.disabled = !connected || !!state.outgoing || !!state.session;
  }
  $('pending-sas-row').hidden = !state.outgoing || !state.outgoingSas;
  $('pending-sas').textContent = state.outgoingSas || '';
  const sas = (state.session && state.session.sas) || '';
  $('host-sas').textContent = sas;
  $('viewer-sas').textContent = sas;

  const role = state.session && state.session.role;
  $('host-banner').hidden = role !== 'host';
  const peer = state.session ? peerLabel(state.session.peer_id, state.session.peer_name) : '';
  renderControllers(role === 'host' ? state.session : null);
  const viewing = role === 'viewer';
  if ($('viewer').hidden === viewing) {
    $('viewer').hidden = !viewing;
    if (viewing) {
      $('viewer-peer').textContent = peer;
      $('viewer-info').textContent = '';
      resetVideo();
      $('viewer-wait').hidden = false;
      const canvas = $('screen');
      canvas.width = 0;
      canvas.height = 0;
      zoomer.reset();
      focusStage();
    } else {
      touchBar?.close();
      releaseAll();
      appWindow.setFullscreen(false).catch(() => {});
    }
  }

  $('pw-state').hidden = !state.hasUnattendedPassword;
  placePanel(role);
}

// ---------------------------------------------------------------- infobulles

// Les explications sont dans des infobulles : tout élément `data-tip` montre
// son texte au survol, au focus ou au clic sur une icône « i ».
const tipBox = document.createElement('div');
tipBox.className = 'tip';
tipBox.setAttribute('role', 'tooltip');
tipBox.hidden = true;
document.body.append(tipBox);
let tipFor = null;

function setTip(el, text) {
  el.dataset.tip = text;
  if (el.classList.contains('info')) {
    el.setAttribute('aria-label', text);
    el.hidden = !text;
  }
  if (tipFor === el) showTip(el);
}

function showTip(el) {
  const text = el.dataset.tip;
  if (!text) return hideTip();
  tipFor = el;
  tipBox.textContent = text;
  tipBox.hidden = false;
  const r = el.getBoundingClientRect();
  const w = tipBox.offsetWidth;
  const h = tipBox.offsetHeight;
  const left = Math.min(Math.max(8, r.left + r.width / 2 - w / 2), innerWidth - w - 8);
  const below = r.bottom + 8;
  tipBox.style.left = `${left}px`;
  tipBox.style.top = `${below + h > innerHeight - 8 ? r.top - h - 8 : below}px`;
}

function hideTip() {
  tipFor = null;
  tipBox.hidden = true;
}

document.addEventListener('mouseover', (e) => {
  const el = e.target.closest && e.target.closest('[data-tip]');
  if (el) showTip(el);
});
document.addEventListener('mouseout', (e) => {
  if (tipFor && !tipFor.contains(e.relatedTarget)) hideTip();
});
document.addEventListener('focusin', (e) => {
  const el = e.target.closest('[data-tip]');
  if (el) showTip(el);
  else hideTip();
});
document.addEventListener('focusout', hideTip);
document.addEventListener('click', (e) => {
  const el = e.target.closest('.info');
  if (!el) return;
  e.preventDefault(); // pas de bascule du bouton radio ou de la case autour
  showTip(el);
});
document.addEventListener('keydown', (e) => {
  if (e.key === 'Escape') hideTip();
});
window.addEventListener('scroll', hideTip, true);

// Le formulaire du serveur est sur l'accueil tant que le serveur n'est pas
// connecté : adresse et mot de passe s'y saisissent directement. Une fois
// connecté, il rejoint les réglages.
function renderServerBox() {
  const { status } = state;
  const online = status === 'connected';
  const box = $('server-form');
  const slot = online ? $('server-slot-settings') : $('server-slot-home');
  if (box.parentElement !== slot) slot.append(box);
  $('server-at-home').hidden = online;

  const address = $('server-address').value.trim();
  const msg = state.statusMessage || '';
  let title;
  let text = ''; // état à lire tout de suite (erreurs)
  let tip = ''; // explication, dans l'infobulle
  let tone = 'setup';
  let badAddress = false;
  let badPassword = false;
  if (online) {
    title = address ? `Connecté à ${address}` : 'Connecté au serveur';
    tone = 'ok';
  } else if (status === 'connecting') {
    title = 'Connexion au serveur…';
  } else if (status === 'error') {
    // Le cœur annonce « Mot de passe du serveur incorrect. » sans nouvel essai.
    badPassword = /mot de passe du serveur/i.test(msg);
    badAddress = state.retrying;
    title = badPassword ? 'Mot de passe du serveur refusé'
      : state.retrying ? 'Serveur injoignable' : 'Connexion au serveur impossible';
    text = msg;
    if (state.retrying) tip = 'Vous pouvez corriger l\'adresse sans attendre le prochain essai.';
    tone = 'warn';
  } else if (!state.serverConfigured) {
    title = 'Connectez SynKeus à votre serveur';
    tip = 'Le serveur met les ordinateurs en relation. Votre numéro apparaîtra ensuite.';
  } else {
    title = 'Non connecté au serveur';
    text = msg;
    tip = 'Vérifiez l\'adresse et le mot de passe, puis connectez-vous.';
  }
  $('server-title').textContent = title;
  $('server-message').textContent = text;
  $('server-message').hidden = !text;
  setTip($('server-tip'), tip);
  box.className = `server-box tone-${tone}`;
  $('server-address').classList.toggle('bad', badAddress);
  $('server-password').classList.toggle('bad', badPassword);
  $('server-password').placeholder = state.serverConfigured && !badPassword ? 'Vide : inchangé' : 'Facultatif';
}

// Texte sous « Être aidé » : il dépend du serveur et du service système.
function updateIntro() {
  const connected = state.status === 'connected' && state.myId;
  setTip($('my-id-intro'), !connected
    ? 'Votre numéro apparaîtra dès la connexion au serveur.'
    : state.serviceInstalled
      ? 'Numéro de l\'application, pour une prise en main acceptée sur cet appareil :'
      : 'Donnez ce numéro à la personne qui vous aide.');
  $('my-id').classList.toggle('offline', !connected);
}

// Onglets du bas : Accueil, Ordinateurs, Réglages.
function setView(name) {
  for (const v of ['home', 'book', 'settings']) $(`view-${v}`).hidden = v !== name;
  for (const tab of document.querySelectorAll('.tab')) {
    if (tab.dataset.view === name) tab.setAttribute('aria-current', 'page');
    else tab.removeAttribute('aria-current');
  }
}

// Hôte : les personnes qui contrôlent, à la couleur de leur curseur ; avec
// plusieurs, chacune a son code de sécurité et peut être déconnectée seule.
function renderControllers(session) {
  const box = $('host-peer');
  const list = session ? (session.controllers || []) : [];
  const several = list.length > 1;
  $('host-verb').textContent = several ? 'qui contrôlent' : 'qui contrôle';
  $('host-sas-badge').hidden = several;
  const key = JSON.stringify(list.map((c) => [c.id, c.name, c.color, c.sas]).concat([state.book.contacts.length, session ? session.peer_id : '']));
  if (box.dataset.key === key) return;
  box.dataset.key = key;
  box.replaceChildren();
  if (!session) return;
  const shown = list.length ? list : [{ id: session.peer_id, name: session.peer_name, color: '#ff8a00', sas: session.sas }];
  for (const c of shown) {
    const el = document.createElement('span');
    el.className = 'ctl';
    const dot = document.createElement('i');
    dot.className = 'ctl-dot';
    dot.style.background = c.color;
    const name = document.createElement('strong');
    name.textContent = peerLabel(c.id, c.name);
    el.append(dot, name);
    if (several) {
      const sas = document.createElement('span');
      sas.className = 'sas-badge';
      sas.title = 'Code de sécurité de sa session : le même doit s\'afficher chez cette personne.';
      sas.textContent = `🔒 ${c.sas}`;
      const kick = document.createElement('button');
      kick.className = 'ctl-kick';
      kick.type = 'button';
      kick.textContent = '×';
      kick.title = kick.ariaLabel = `Déconnecter ${peerLabel(c.id, c.name)}`;
      kick.addEventListener('click', () => call('end_controller', { peerId: c.id }));
      el.append(sas, kick);
    }
    box.append(el);
  }
}

// ---------------------------------------------------------------- panneau de session

function placePanel(role) {
  const panel = $('session-panel');
  const hostSlot = $('host-slot');
  const viewerSlot = $('viewer-slot');
  hostSlot.hidden = role !== 'host';
  viewerSlot.hidden = role !== 'viewer' || !state.panelOpen;
  const slot = role === 'host' ? hostSlot : role === 'viewer' ? viewerSlot : document.body;
  if (panel.parentElement !== slot) slot.append(panel);
  panel.classList.toggle('placed', !!role);
  $('sp-peer').textContent = role ? peerLabel(state.session.peer_id, state.session.peer_name) : '';
  $('unread').hidden = !state.unread;
  $('unread').textContent = state.unread;
}

function resetPanel() {
  $('chat-log').replaceChildren();
  $('transfers').replaceChildren();
  state.unread = 0;
}

// from : auteur, quand la session compte plusieurs contrôleurs.
function addChat(kind, text, from = '') {
  const log = $('chat-log');
  const li = document.createElement('li');
  li.className = `msg ${kind}`;
  if (kind === 'sys') {
    li.textContent = text;
  } else {
    if (from) {
      const author = document.createElement('span');
      author.className = 'author';
      author.textContent = from;
      li.append(author);
    }
    const bubble = document.createElement('span');
    bubble.className = 'bubble';
    bubble.textContent = text;
    const time = document.createElement('time');
    time.textContent = timeNow();
    li.append(bubble, time);
  }
  log.append(li);
  log.scrollTop = log.scrollHeight;
  const hidden = state.session && state.session.role === 'viewer' && !state.panelOpen;
  if (kind !== 'me' && hidden) state.unread++;
}

const transfers = new Map(); // « in-3 » / « out-3 » → { el, size, name }

function transferKey(e) {
  return `${e.incoming ? 'in' : 'out'}-${e.id}`;
}

function onTransfer(e) {
  const key = transferKey(e);
  if (e.kind === 'transfer_started') {
    const li = document.createElement('li');
    li.className = 'transfer';
    li.innerHTML = '<span class="dir"></span><span class="name"></span><button class="act btn btn-ghost btn-small" type="button">Annuler</button><progress max="1" value="0"></progress><span class="detail"></span>';
    li.querySelector('.dir').textContent = e.incoming ? '↓' : '↑';
    li.querySelector('.dir').title = e.incoming ? 'Reçu' : 'Envoyé';
    li.querySelector('.name').textContent = e.name;
    li.querySelector('.name').title = e.name;
    li.querySelector('.detail').textContent = `0 / ${formatSize(e.size)}`;
    li.querySelector('progress').max = Math.max(e.size, 1);
    li.querySelector('.act').addEventListener('click', () => call('cancel_transfer', { id: e.id, incoming: e.incoming }));
    $('transfers').prepend(li);
    transfers.set(key, { el: li, size: e.size, name: e.name });
    return;
  }
  const t = transfers.get(key);
  if (!t) return;
  const info = t.el.querySelector('.detail');
  const act = t.el.querySelector('.act');
  const bar = t.el.querySelector('progress');
  if (e.kind === 'transfer_progress') {
    bar.value = e.done;
    info.textContent = `${formatSize(e.done)} / ${formatSize(t.size)}`;
  } else if (e.kind === 'transfer_done') {
    bar.value = bar.max;
    info.textContent = `${formatSize(t.size)} · ${e.incoming ? 'reçu' : 'envoyé'}`;
    if (e.incoming) {
      act.textContent = 'Afficher';
      act.replaceWith(act.cloneNode(true));
      t.el.querySelector('.act').addEventListener('click', () => call('reveal_file', { path: e.path }));
      addChat('sys', `Fichier reçu : ${t.name}`);
    } else {
      act.remove();
    }
    transfers.delete(key);
  } else if (e.kind === 'transfer_failed') {
    bar.remove();
    act.remove();
    info.textContent = e.message;
    info.classList.add('error');
    transfers.delete(key);
  }
}

function sendFiles(paths) {
  if (!paths || !paths.length) return;
  if (!state.session) return toast('Les fichiers s\'envoient pendant une session.', 'error');
  call('send_files', { paths });
}

function applyConfig(cfg) {
  $('server-address').value = cfg.server_address;
  $('auto-connect').checked = cfg.auto_connect;
  $('close-to-tray').checked = cfg.close_to_tray;
  $('remote-id').value = formatId(cfg.last_remote_id);
  state.serverConfigured = !!cfg.server_address;
  state.unattended = !!cfg.unattended;
  document.querySelector(`input[name=access][value=${cfg.unattended ? 'unattended' : 'standard'}]`).checked = true;
  $('unattended-fields').hidden = !cfg.unattended;
  state.hasUnattendedPassword = cfg.has_unattended_password;
  $('hide-cursors').checked = cfg.hide_cursors;
  $('share-clipboard').checked = cfg.share_clipboard;
  $('open-downloads').title = cfg.download_dir;
  $('device-name').value = cfg.device_name;
  $('device-name').placeholder = cfg.host_name;
  $('device-name').dataset.saved = cfg.device_name;
}

// ---------------------------------------------------------------- événements du cœur

let incomingTimer = null;

function showIncoming(requestId, fromId, sas, fromName) {
  const dialog = $('incoming-dialog');
  dialog.dataset.requestId = requestId;
  $('incoming-id').textContent = peerLabel(fromId, fromName);
  $('incoming-name-note').hidden = !fromName;
  $('incoming-sas').textContent = sas;
  let left = 45;
  const tick = () => {
    $('incoming-countdown').textContent = `${left} s`;
    if (left-- <= 0) closeIncoming();
  };
  clearInterval(incomingTimer);
  tick();
  incomingTimer = setInterval(tick, 1000);
  if (!dialog.open) dialog.showModal();
}

function closeIncoming() {
  clearInterval(incomingTimer);
  const dialog = $('incoming-dialog');
  delete dialog.dataset.requestId;
  if (dialog.open) dialog.close();
}

function answerIncoming(accept) {
  const id = $('incoming-dialog').dataset.requestId;
  closeIncoming();
  if (id !== undefined) call('respond', { requestId: Number(id), accept });
}

function showCertificate(c) {
  $('cert-server').textContent = c.server;
  $('cert-fp').textContent = c.fingerprint;
  $('cert-changed').hidden = !c.previous;
  const dialog = $('cert-dialog');
  dialog.dataset.fingerprint = c.fingerprint;
  if (!dialog.open) dialog.showModal();
}

function onEvent(e) {
  // Fréquents : traités sans redessiner l'interface.
  if (e.kind === 'cursor') return onRemoteCursor(e);
  if (e.kind === 'cursor_shape') return addCursorShape(e);
  // Contrôleur : les curseurs des autres contrôleurs.
  if (e.kind === 'controllers' && e.you) return pointers.update(e.you, e.list);
  switch (e.kind) {
    case 'server_status':
      state.status = e.status;
      state.statusMessage = e.message;
      state.retrying = e.retrying;
      if (e.status !== 'connected') {
        state.myId = null;
        state.outgoing = null;
      } else {
        // Accepté : le cœur garde ce qu'il faut, le champ ne sert plus qu'à en changer.
        $('server-password').value = '';
      }
      break;
    case 'registered':
      state.myId = e.id;
      maybeCheckUpdate();
      break;
    case 'certificate_untrusted':
      showCertificate(e);
      break;
    case 'incoming_request':
      showIncoming(e.request_id, e.from_id, e.sas, e.from_name);
      break;
    case 'incoming_cancelled':
      if ($('incoming-dialog').dataset.requestId === String(e.request_id)) {
        closeIncoming();
        toast('La demande de prise en main a été annulée.');
      }
      break;
    case 'unattended_accepted':
      toast(`Accès sans surveillance accordé à ${peerLabel(e.from_id, e.from_name)}.`);
      break;
    case 'connect_refused':
      state.outgoing = null;
      toast(e.message, 'error');
      break;
    case 'request_secured':
      state.outgoingSas = e.sas;
      break;
    case 'session_started':
      keyboard.reset();
      setRemoteSystem('');
      state.outgoing = null;
      state.session = { role: e.role, peer_id: e.peer_id, peer_name: e.peer_name, sas: e.sas };
      state.panelOpen = false;
      resetPanel();
      closeIncoming();
      break;
    case 'address_book':
      state.book = e.book;
      renderBook();
      break;
    case 'chat_message':
      addChat(e.from_me ? 'me' : 'peer', e.text, e.from);
      break;
    case 'clipboard_received':
      addChat('sys', `Presse-papier reçu (${e.chars} caractère${e.chars > 1 ? 's' : ''}).`);
      break;
    case 'transfer_started':
    case 'transfer_progress':
    case 'transfer_done':
    case 'transfer_failed':
      onTransfer(e);
      break;
    case 'controllers':
      if (state.session) state.session.controllers = e.list;
      break;
    case 'session_ended':
      state.session = null;
      toast(e.message);
      break;
    case 'screen_info':
      screenSize = `${e.width} × ${e.height}`;
      setRemoteSystem(e.os);
      showVideoInfo();
      break;
    case 'host_error':
      toast(`Appareil distant : ${e.message}`, 'error', 10000);
      break;
    case 'notice':
      state.outgoing = state.outgoing && state.status === 'connected' ? state.outgoing : null;
      toast(e.message);
      break;
  }
  render();
}

// ---------------------------------------------------------------- écran distant

// Chaque message est `[type][…]` : 1 = JPEG, 5 = H.264
// (`[5][drapeaux : 1 = image clé][numéro : u32][Annex B]`).
const FRAME_JPEG = 1;
const FRAME_H264 = 5;
// Pour savoir si le moteur décode le H.264 : Constrained Baseline, niveau 5.1
// (jusqu'à la 4K), ce que produit OpenH264. Le code exact est lu dans le flux.
const H264_PROBE = 'avc1.42E033';

const canvas = $('screen');
const ctx = canvas.getContext('2d', { alpha: false });
// Curseurs des autres contrôleurs (session à plusieurs).
const pointers = createSynkeusPointers($('viewer-stage'), canvas);
let pendingJpeg = null;
let drawingJpeg = false;
let screenSize = '';
let videoCodec = '';

function showVideoInfo() {
  $('viewer-info').textContent = [screenSize, videoCodec].filter(Boolean).join(' · ');
}

function paint(image, width, height) {
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
    zoomer.refresh();
    updateRemoteCursor();
  }
  ctx.drawImage(image, 0, 0);
  $('viewer-wait').hidden = true;
}

function setCodec(name) {
  if (videoCodec !== name) {
    videoCodec = name;
    showVideoInfo();
  }
}

async function drawJpegs() {
  drawingJpeg = true;
  while (pendingJpeg) {
    const data = pendingJpeg;
    pendingJpeg = null; // seule la plus récente compte
    try {
      const bitmap = await createImageBitmap(new Blob([data], { type: 'image/jpeg' }));
      paint(bitmap, bitmap.width, bitmap.height);
      bitmap.close();
    } catch (err) {
      console.warn('image illisible', err);
    }
  }
  drawingJpeg = false;
}

// Décodage H.264 par WebCodecs. Après une erreur ou un retard, on attend
// la prochaine image clé, que l'on demande à l'hôte.
let decoder = null;
let decoderConfig = null;
let waitingKey = true;
let timestamp = 0;

function requestKeyframe() {
  waitingKey = true;
  invoke('request_keyframe').catch(() => {});
}

function newDecoder() {
  const d = new VideoDecoder({
    output: (frame) => {
      paint(frame, frame.displayWidth, frame.displayHeight);
      frame.close();
    },
    error: (err) => {
      console.warn('décodage H.264', err);
      if (decoder === d) decoder = null;
      requestKeyframe();
    },
  });
  decoderConfig = null;
  return d;
}

// ---------------------------------------------------------------- curseur distant
//
// La capture ne contient pas le curseur : l'hôte envoie sa position et sa
// forme. Au-dessus de l'image, le curseur local prend la forme du curseur
// distant (sans délai). Quand le contrôleur ne bouge pas la souris (quelqu'un
// s'en sert sur l'ordinateur distant), le curseur distant est dessiné à sa
// position.

const remoteCursorEl = $('remote-cursor');
const cursorShapes = new Map();
let remoteCursor = null;
let pointerOverScreen = false;
let lastLocalMove = 0;
let cursorTimer = 0;
const LOCAL_DRIVE_MS = 600;

function addCursorShape(e) {
  const raw = atob(e.rgba);
  const pixels = new Uint8ClampedArray(raw.length);
  for (let i = 0; i < raw.length; i++) pixels[i] = raw.charCodeAt(i);
  const c = document.createElement('canvas');
  c.width = e.width;
  c.height = e.height;
  c.getContext('2d').putImageData(new ImageData(pixels, e.width, e.height), 0, 0);
  cursorShapes.set(e.id, { canvas: c, url: c.toDataURL(), hotX: e.hot_x, hotY: e.hot_y });
  if (remoteCursor?.shape === e.id) updateRemoteCursor();
}

function onRemoteCursor(e) {
  remoteCursor = e;
  updateRemoteCursor();
}

function updateRemoteCursor() {
  pointers.refresh();
  const shape = remoteCursor && cursorShapes.get(remoteCursor.shape);
  const css = shape ? `url(${shape.url}) ${shape.hotX} ${shape.hotY}, default` : 'default';
  if (canvas.style.cursor !== css) canvas.style.cursor = css;

  const driving = pointerOverScreen && performance.now() - lastLocalMove < LOCAL_DRIVE_MS;
  const r = canvas.getBoundingClientRect();
  if (!remoteCursor?.visible || driving || !shape || !r.width || !canvas.width) {
    remoteCursorEl.hidden = true;
    return;
  }
  const stageEl = $('viewer-stage');
  const stage = stageEl.getBoundingClientRect();
  // Même échelle que l'image (affichée réduite ou agrandie).
  const scale = r.width / canvas.width;
  if (remoteCursorEl.width !== shape.canvas.width || remoteCursorEl.height !== shape.canvas.height
      || remoteCursorEl.dataset.shape !== String(remoteCursor.shape)) {
    remoteCursorEl.width = shape.canvas.width;
    remoteCursorEl.height = shape.canvas.height;
    remoteCursorEl.getContext('2d').drawImage(shape.canvas, 0, 0);
    remoteCursorEl.dataset.shape = String(remoteCursor.shape);
  }
  // La scène défile quand l'écran est zoomé : position dans son contenu.
  const left = r.left - stage.left + stageEl.scrollLeft + remoteCursor.x * r.width - shape.hotX * scale;
  const top = r.top - stage.top + stageEl.scrollTop + remoteCursor.y * r.height - shape.hotY * scale;
  remoteCursorEl.style.transform = `translate(${left}px, ${top}px) scale(${scale})`;
  remoteCursorEl.hidden = false;
}

function localPointerMoved() {
  pointerOverScreen = true;
  lastLocalMove = performance.now();
  remoteCursorEl.hidden = true;
  clearTimeout(cursorTimer);
  // Une fois la souris locale immobile, le curseur distant réapparaît.
  cursorTimer = setTimeout(updateRemoteCursor, LOCAL_DRIVE_MS + 20);
}

canvas.addEventListener('mouseleave', () => {
  pointerOverScreen = false;
  updateRemoteCursor();
});
window.addEventListener('resize', updateRemoteCursor);
$('viewer-stage').addEventListener('scroll', updateRemoteCursor);

// ---------------------------------------------------------------- zoom

// Au doigt, le clavier du téléphone se fermerait si la scène prenait le focus.
function focusStage() {
  if (!TOUCH) $('viewer-stage').focus();
}

let touchBar = null;
const zoomer = createSynkeusZoom($('viewer-stage'), canvas, () => {
  $('zoom-fit').textContent = zoomer.label();
  touchBar?.showZoom();
  updateRemoteCursor();
});
for (const [id, dir] of [['zoom-out', -1], ['zoom-fit', 0], ['zoom-in', 1]]) {
  $(id).addEventListener('click', () => {
    zoomer.step(dir);
    focusStage();
  });
}

function resetCursor() {
  pointers.clear();
  cursorShapes.clear();
  remoteCursor = null;
  remoteCursorEl.hidden = true;
  delete remoteCursorEl.dataset.shape;
  canvas.style.cursor = 'default';
}

function resetVideo() {
  resetCursor();
  if (decoder && decoder.state !== 'closed') decoder.close();
  decoder = null;
  decoderConfig = null;
  waitingKey = true;
  pendingJpeg = null;
  screenSize = '';
  videoCodec = '';
}

function decodeH264(bytes) {
  const key = (bytes[1] & 1) === 1;
  if (!decoder) {
    decoder = newDecoder();
    waitingKey = true;
  }
  if (!key && (waitingKey || decoder.decodeQueueSize > 6)) {
    // Image inutilisable seule, ou décodeur débordé : on saute jusqu'à la
    // prochaine image clé.
    if (!waitingKey) requestKeyframe();
    return;
  }
  const { data, config } = annexBToAvc(bytes.subarray(6));
  if (config && !sameConfig(config, decoderConfig)) {
    // Premier flux, ou taille d'écran changée.
    decoder.configure(config);
    decoderConfig = config;
  }
  if (!decoderConfig) {
    if (!waitingKey) requestKeyframe();
    return;
  }
  waitingKey = false;
  setCodec('H.264');
  decoder.decode(new EncodedVideoChunk({
    type: key ? 'key' : 'delta',
    timestamp: (timestamp += 66_667),
    data,
  }));
}

const frames = new Channel();
frames.onmessage = (data) => {
  if ($('viewer').hidden) return;
  const bytes = data instanceof ArrayBuffer ? new Uint8Array(data) : Uint8Array.from(data);
  if (bytes[0] === FRAME_H264 && bytes.length > 6) {
    decodeH264(bytes);
  } else if (bytes[0] === FRAME_JPEG) {
    setCodec('JPEG');
    pendingJpeg = bytes.subarray(1);
    if (!drawingJpeg) drawJpegs();
  }
};

// Annonce au cœur les formats que ce moteur web sait décoder.
async function probeDecoders() {
  const codecs = [];
  try {
    if (typeof VideoDecoder !== 'undefined') {
      const { supported } = await VideoDecoder.isConfigSupported({ codec: H264_PROBE, optimizeForLatency: true });
      if (supported) codecs.push('h264');
    }
  } catch (err) {
    console.warn('WebCodecs', err);
  }
  await invoke('set_video_decoders', { codecs });
}

// ---------------------------------------------------------------- souris et clavier

const viewing = () => !$('viewer').hidden;
const input = (msg) => invoke('send_input', { msg }).catch(() => {});

function position(e) {
  const r = canvas.getBoundingClientRect();
  if (!r.width || !r.height) return null;
  return {
    x: Math.min(1, Math.max(0, (e.clientX - r.left) / r.width)),
    y: Math.min(1, Math.max(0, (e.clientY - r.top) / r.height)),
  };
}

// Un seul déplacement envoyé par image affichée.
let pendingMove = null;
let moveScheduled = false;
function flushMove() {
  moveScheduled = false;
  if (pendingMove) input({ type: 'mouse_move', ...pendingMove });
  pendingMove = null;
}
canvas.addEventListener('mousemove', (e) => {
  localPointerMoved();
  pendingMove = position(e);
  if (!moveScheduled) {
    moveScheduled = true;
    requestAnimationFrame(flushMove);
  }
});

const BUTTONS = ['left', 'middle', 'right'];
const pressedButtons = new Set();
canvas.addEventListener('mousedown', (e) => {
  const button = BUTTONS[e.button];
  if (!button) return;
  e.preventDefault();
  focusStage();
  const pos = position(e);
  if (pos) input({ type: 'mouse_move', ...pos });
  keyboard.sendAlt();
  pressedButtons.add(button);
  input({ type: 'mouse_button', button, down: true });
});
window.addEventListener('mouseup', (e) => {
  const button = BUTTONS[e.button];
  if (!button || !pressedButtons.delete(button)) return;
  input({ type: 'mouse_button', button, down: false });
});
canvas.addEventListener('contextmenu', (e) => e.preventDefault());

let wheelLines = { x: 0, y: 0 };
canvas.addEventListener('wheel', (e) => {
  e.preventDefault();
  const unit = e.deltaMode === 1 ? 1 : e.deltaMode === 2 ? 10 : 1 / 40;
  wheelLines.x += e.deltaX * unit;
  wheelLines.y += e.deltaY * unit;
  // Un cran de molette ≈ 3 lignes.
  const dx = Math.trunc(wheelLines.x / 3);
  const dy = Math.trunc(wheelLines.y / 3);
  if (dx || dy) {
    wheelLines.x -= dx * 3;
    wheelLines.y -= dy * 3;
    input({ type: 'wheel', dx, dy });
  }
}, { passive: false });

const keyboard = new RemoteKeyboard(input);
function onKey(e, down) {
  if (!viewing() || document.querySelector('dialog[open]')) return;
  // La saisie dans le panneau (chat) reste locale.
  if (e.target instanceof Element && e.target.closest('#session-panel')) return;
  keyboard.handle(e, down);
}
document.addEventListener('keydown', (e) => onKey(e, true), true);
document.addEventListener('keyup', (e) => onKey(e, false), true);

// Sur un écran tactile, tactile.js a son propre champ.
if (!TOUCH) keyboard.attach($('viewer-stage'));

// Rien ne doit rester enfoncé quand la fenêtre perd le focus.
function releaseAll() {
  keyboard.releaseAll();
  for (const button of pressedButtons) input({ type: 'mouse_button', button, down: false });
  pressedButtons.clear();
}
window.addEventListener('blur', () => viewing() && releaseAll());

$('viewer-cad').addEventListener('click', () => {
  keyboard.secureAttention();
  focusStage();
});

// Système de l'hôte : un téléphone a ses propres boutons, et seuls Windows et
// Linux ont Ctrl+Alt+Suppr.
function setRemoteSystem(os) {
  keyboard.setRemote(os);
  touchBar?.setRemote(os);
  $('viewer-cad').hidden = os === 'macos' || os === 'android';
  $('viewer-phone').hidden = os !== 'android' || TOUCH;
}
for (const b of document.querySelectorAll('#viewer-phone [data-key]')) {
  b.addEventListener('click', () => {
    keyboard.press(b.dataset.key, b.dataset.key);
    keyboard.release(b.dataset.key);
    focusStage();
  });
}

if (TOUCH) {
  document.body.classList.add('touch');
  $('touch-bar').hidden = false;
  const pad = createTouchPad($('viewer-screen'), $('viewer-stage'), canvas, zoomer);
  const code = (key) => ({ Control: 'ControlLeft', Alt: 'AltLeft' })[key] || key;
  const down = (key) => keyboard.press(keyboard.translate(key, code(key)), code(key));
  touchBar = createTouchBar($('touch-bar'), pad, zoomer, {
    down,
    up: (key) => keyboard.release(code(key)),
    char(c) {
      input({ type: 'key', key: c, code: 'Text', down: true });
      input({ type: 'key', key: c, code: 'Text', down: false });
    },
  });
}

// ---------------------------------------------------------------- actions

$('server-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  await call('connect_server', {
    serverAddress: $('server-address').value,
    serverPassword: $('server-password').value,
    autoConnect: $('auto-connect').checked,
  });
  state.serverConfigured = true;
  render();
});
$('server-disconnect').addEventListener('click', () => call('disconnect_server'));

for (const id of ['auto-connect', 'close-to-tray']) {
  $(id).addEventListener('change', () => call('save_preferences', {
    autoConnect: $('auto-connect').checked,
    closeToTray: $('close-to-tray').checked,
  }));
}

$('copy-id').addEventListener('click', async () => {
  await navigator.clipboard.writeText(formatId(state.myId));
  toast('Numéro copié.', 'info', 2500);
});

$('remote-id').addEventListener('blur', (e) => {
  e.target.value = formatId(e.target.value);
});

$('remote-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  const targetId = $('remote-id').value;
  await call('request_session', { targetId, accessPassword: $('remote-pw').value || null });
  state.outgoing = targetId.replace(/\D/g, '');
  state.outgoingSas = null;
  $('remote-pw').value = '';
  render();
});
$('pending-cancel').addEventListener('click', () => {
  state.outgoing = null;
  call('cancel_request');
  render();
});

for (const radio of document.querySelectorAll('input[name=access]')) {
  radio.addEventListener('change', () => {
    $('unattended-fields').hidden = radio.value !== 'unattended' || !radio.checked;
  });
}
$('save-access').addEventListener('click', async () => {
  const enabled = document.querySelector('input[name=access]:checked').value === 'unattended';
  const pw = $('unattended-pw').value;
  if (enabled && (pw || !state.hasUnattendedPassword)) {
    if (pw.length < 8) return toast('Le mot de passe doit contenir au moins 8 caractères.', 'error');
    if (pw !== $('unattended-pw2').value) return toast('Les deux mots de passe ne correspondent pas.', 'error');
  }
  await call('set_unattended', { enabled, password: enabled && pw ? pw : null });
  $('unattended-pw').value = '';
  $('unattended-pw2').value = '';
  if (enabled) state.hasUnattendedPassword = true;
  state.unattended = enabled;
  toast(enabled ? 'Accès sans surveillance activé.' : 'Mode standard : chaque demande devra être acceptée.');
  render();
});

$('incoming-accept').addEventListener('click', () => answerIncoming(true));
$('incoming-refuse').addEventListener('click', () => answerIncoming(false));
$('incoming-dialog').addEventListener('cancel', (e) => {
  e.preventDefault();
  answerIncoming(false);
});

$('cert-trust').addEventListener('click', () => {
  const dialog = $('cert-dialog');
  call('trust_certificate', { fingerprint: dialog.dataset.fingerprint });
  dialog.close();
});
$('cert-cancel').addEventListener('click', () => $('cert-dialog').close());

for (const button of document.querySelectorAll('.about-open')) {
  button.addEventListener('click', () => $('about-dialog').showModal());
}
$('about-close').addEventListener('click', () => $('about-dialog').close());

$('chat-form').addEventListener('submit', (e) => {
  e.preventDefault();
  const input = $('chat-input');
  const text = input.value.trim();
  if (!text) return;
  call('send_chat', { text });
  input.value = '';
});
$('pick-files').addEventListener('click', async () => sendFiles(await call('pick_files')));
$('open-downloads').addEventListener('click', () => call('open_download_dir'));
$('hide-cursors').addEventListener('change', (e) => call('set_hide_cursors', { enabled: e.target.checked }));
$('share-clipboard').addEventListener('change', (e) => call('set_share_clipboard', { enabled: e.target.checked }));
$('viewer-panel-toggle').addEventListener('click', () => {
  state.panelOpen = !state.panelOpen;
  if (state.panelOpen) state.unread = 0;
  render();
  if (!state.panelOpen) focusStage();
  else if (!TOUCH) $('chat-input').focus();
});

// Glisser-déposer de fichiers sur la fenêtre pendant une session.
appWebview.onDragDropEvent((event) => {
  const { type, paths } = event.payload;
  document.body.classList.toggle('dragging', !!state.session && (type === 'enter' || type === 'over'));
  if (type === 'drop') sendFiles(paths);
});

$('host-end').addEventListener('click', () => call('end_session'));

for (const tab of document.querySelectorAll('.tab')) {
  tab.addEventListener('click', () => setView(tab.dataset.view));
}

// ---------------------------------------------------------------- nom de l'appareil

async function saveDeviceName() {
  const input = $('device-name');
  const name = input.value.trim();
  if (name === input.dataset.saved) return;
  await call('set_device_name', { name });
  input.dataset.saved = name;
  toast(name ? `Cet appareil s'appelle maintenant « ${name} ».` : "Cet appareil a repris son nom d'origine.", 'info', 3000);
}
$('name-form').addEventListener('submit', (e) => {
  e.preventDefault();
  $('device-name').blur();
});
$('device-name').addEventListener('change', saveDeviceName);

// ---------------------------------------------------------------- carnet d'adresses

let bookFilter = '';
let bookNewGroup = false;
let drag = null; // { id, row, target }

function node(tag, cls, text) {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text !== undefined) n.textContent = text;
  return n;
}

function iconButton(text, title, onClick, cls = '') {
  const b = node('button', `icon-btn ${cls}`, text);
  b.type = 'button';
  b.title = title;
  b.setAttribute('aria-label', title);
  b.addEventListener('click', (e) => {
    e.stopPropagation();
    onClick(b);
  });
  return b;
}

function lastSeen(secs) {
  if (!secs) return 'jamais connecté';
  const date = new Date(secs * 1000);
  const days = Math.floor((new Date().setHours(0, 0, 0, 0) - new Date(date).setHours(0, 0, 0, 0)) / 86400000);
  const time = date.toLocaleTimeString('fr-FR', { hour: '2-digit', minute: '2-digit' });
  if (days <= 0) return `aujourd'hui à ${time}`;
  if (days === 1) return `hier à ${time}`;
  if (days < 7) return `il y a ${days} jours`;
  return `le ${date.toLocaleDateString('fr-FR')}`;
}

async function editBook(edit) {
  state.book = await call('edit_address_book', { edit });
  renderBook();
}

function connectTo(id) {
  if ($('remote-connect').disabled) return toast("Connectez-vous d'abord au serveur.", 'error', 3000);
  setView('home');
  $('remote-id').value = formatId(id);
  $('remote-form').requestSubmit();
}

// Remplace l'élément `target` par un champ ; `save(valeur)` à la validation.
function inlineEdit(target, value, placeholder, save) {
  const input = node('input', 'inline-edit');
  input.value = value;
  input.placeholder = placeholder;
  input.maxLength = 64;
  let done = false;
  const finish = async (keep) => {
    if (done) return;
    done = true;
    if (keep) {
      try {
        await save(input.value.trim());
      } catch {
        // Message déjà affiché.
      }
    }
    renderBook();
  };
  input.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') finish(true);
    if (e.key === 'Escape') finish(false);
  });
  input.addEventListener('blur', () => finish(true));
  input.addEventListener('click', (e) => e.stopPropagation());
  target.replaceWith(input);
  input.focus();
  input.select();
}

function contactRow(c) {
  const row = node('div', 'book-row');
  row.dataset.id = c.id;
  row.title = 'Double-cliquez pour prendre la main';
  if (digitsOf($('remote-id').value) === c.id) row.classList.add('selected');

  const handle = node('span', 'handle', '⠿');
  handle.title = 'Glisser pour ranger';
  handle.addEventListener('pointerdown', (e) => startDrag(e, row, handle));
  handle.addEventListener('pointermove', (e) => drag && updateDrop(e.clientX, e.clientY));
  handle.addEventListener('pointerup', () => finishDrag(true));
  handle.addEventListener('pointercancel', () => finishDrag(false));
  // Fin d'un glisser : ne pas sélectionner la ligne.
  handle.addEventListener('click', (e) => e.stopPropagation());

  const main = node('div', 'book-main');
  const title = node('span', 'book-title', c.alias || c.name || formatId(c.id));
  const sub = [formatId(c.id)];
  if (c.alias && c.name) sub.push(c.name);
  sub.push(lastSeen(c.last_connected));
  if (c.connections > 1) sub.push(`${c.connections} connexions`);
  main.append(title, node('span', 'book-sub', sub.join(' · ')));

  const actions = node('div', 'book-actions');
  const go = node('button', 'btn btn-primary btn-small book-connect', 'Connexion');
  go.type = 'button';
  go.addEventListener('click', (e) => {
    e.stopPropagation();
    connectTo(c.id);
  });
  actions.append(go);
  actions.append(iconButton('✎', 'Renommer', () =>
    inlineEdit(title, c.alias, c.name || formatId(c.id), (alias) => editBook({ op: 'rename', id: c.id, alias }))));
  if (state.book.groups.length) {
    const select = node('select');
    select.title = 'Groupe';
    select.setAttribute('aria-label', 'Groupe');
    for (const g of [''].concat(state.book.groups)) {
      const opt = node('option', '', g || 'Sans groupe');
      opt.value = g;
      opt.selected = g === c.group;
      select.append(opt);
    }
    select.addEventListener('click', (e) => e.stopPropagation());
    select.addEventListener('change', () => editBook({ op: 'move', id: c.id, group: select.value, index: 1e6 }));
    actions.append(select);
  }
  // Suppression en deux clics : pas de boîte de dialogue.
  actions.append(iconButton('🗑', 'Retirer du carnet', (b) => {
    if (b.dataset.armed) return editBook({ op: 'remove', id: c.id });
    b.dataset.armed = '1';
    b.textContent = 'Retirer ?';
    setTimeout(() => {
      delete b.dataset.armed;
      b.textContent = '🗑';
    }, 3000);
  }, 'danger'));

  row.append(handle, main, actions);
  row.addEventListener('click', () => {
    $('remote-id').value = formatId(c.id);
    for (const r of document.querySelectorAll('.book-row.selected')) r.classList.remove('selected');
    row.classList.add('selected');
  });
  row.addEventListener('dblclick', () => connectTo(c.id));
  return row;
}

function groupHead(group, count) {
  const head = node('div', 'group-head');
  const h = node('h3', '', group || 'Sans groupe');
  h.append(node('span', 'count', ` · ${count}`));
  head.append(h);
  if (group) {
    const i = state.book.groups.indexOf(group);
    head.append(iconButton('✎', 'Renommer le groupe', () =>
      inlineEdit(h, group, 'Nom du groupe', (name) => name && name !== group && editBook({ op: 'rename_group', old: group, new: name }))));
    if (i > 0) head.append(iconButton('↑', 'Monter le groupe', () => editBook({ op: 'move_group', name: group, index: i - 1 })));
    if (i < state.book.groups.length - 1) {
      head.append(iconButton('↓', 'Descendre le groupe', () => editBook({ op: 'move_group', name: group, index: i + 1 })));
    }
    head.append(iconButton('✕', 'Supprimer le groupe (ses ordinateurs restent dans le carnet)', () =>
      editBook({ op: 'remove_group', name: group }), 'danger'));
  }
  return head;
}

function renderBook() {
  const box = $('book');
  box.replaceChildren();
  const q = bookFilter.trim().toLowerCase();
  const qDigits = digitsOf(q);
  const match = (c) => !q
    || [c.alias, c.name].some((v) => v.toLowerCase().includes(q))
    || (qDigits && c.id.includes(qDigits));
  box.classList.toggle('book-searching', !!q);
  const { groups, contacts } = state.book;
  for (const group of [''].concat(groups)) {
    const items = contacts.filter((c) => c.group === group && match(c));
    // Sans groupe : affiché s'il contient quelque chose, ou comme zone de dépôt.
    if (q && !items.length) continue;
    if (!group && !items.length && !groups.length) continue;
    const section = node('div', 'book-group');
    section.dataset.group = group;
    if (groups.length) section.append(groupHead(group, items.length));
    const list = node('div', 'book-list');
    for (const c of items) list.append(contactRow(c));
    section.append(list);
    box.append(section);
  }
  if (bookNewGroup) {
    bookNewGroup = false;
    const placeholder = node('h3');
    box.append(placeholder);
    inlineEdit(placeholder, '', 'Nom du nouveau groupe', async (name) => {
      if (name) await editBook({ op: 'add_group', name });
    });
  }
  $('book-empty').hidden = contacts.length > 0 || groups.length > 0;
  render();
}

// Glisser-déposer à la souris (le glisser-déposer HTML est réservé aux
// fichiers dans la fenêtre).
function startDrag(e, row, handle) {
  if (bookFilter.trim() || e.button !== 0) return;
  e.preventDefault();
  handle.setPointerCapture(e.pointerId);
  drag = { id: row.dataset.id, row, target: null };
  row.classList.add('dragging');
}

function clearDropMarks() {
  for (const n of document.querySelectorAll('.drop-before, .drop-after, .drop-into')) {
    n.classList.remove('drop-before', 'drop-after', 'drop-into');
  }
}

function updateDrop(x, y) {
  clearDropMarks();
  const under = document.elementFromPoint(x, y);
  const row = under && under.closest('.book-row');
  const section = under && under.closest('.book-group');
  drag.target = null;
  if (row && row !== drag.row) {
    const r = row.getBoundingClientRect();
    const after = y > r.top + r.height / 2;
    row.classList.add(after ? 'drop-after' : 'drop-before');
    drag.target = { group: row.closest('.book-group').dataset.group, id: row.dataset.id, after };
  } else if (section && !row) {
    section.classList.add('drop-into');
    drag.target = { group: section.dataset.group };
  }
}

async function finishDrag(drop) {
  if (!drag) return;
  const d = drag;
  drag = null;
  clearDropMarks();
  d.row.classList.remove('dragging');
  if (!drop || !d.target) return;
  const t = d.target;
  // Position parmi les autres entrées du groupe visé.
  const others = state.book.contacts.filter((c) => c.group === t.group && c.id !== d.id);
  let index = others.length;
  if (t.id) {
    const i = others.findIndex((c) => c.id === t.id);
    if (i >= 0) index = t.after ? i + 1 : i;
  }
  await editBook({ op: 'move', id: d.id, group: t.group, index });
}

$('book-search').addEventListener('input', (e) => {
  bookFilter = e.target.value;
  renderBook();
});
$('book-add-group').addEventListener('click', () => {
  bookNewGroup = true;
  renderBook();
});
$('book-add').addEventListener('click', () => {
  $('book-add-form').hidden = false;
  $('book-add-id').value = $('remote-id').value;
  $('book-add-id').focus();
});
$('book-add-cancel').addEventListener('click', () => {
  $('book-add-form').hidden = true;
});
$('book-add-id').addEventListener('blur', (e) => {
  e.target.value = formatId(e.target.value);
});
$('book-add-form').addEventListener('submit', async (e) => {
  e.preventDefault();
  await editBook({ op: 'add', id: $('book-add-id').value, alias: $('book-add-alias').value, group: '' });
  $('book-add-form').hidden = true;
  $('book-add-id').value = '';
  $('book-add-alias').value = '';
});

// ---------------------------------------------------------------- services

let serviceState = null;

function renderService(s) {
  serviceState = s;
  $('session-service').textContent = s.session ? 'Désinstaller' : 'Installer';
  $('system-service-row').hidden = !s.system_supported;
  const sys = s.system;
  $('system-service').textContent = sys.installed ? 'Désinstaller' : 'Installer';
  renderServiceId(sys);
  const info = $('system-service-info');
  info.hidden = !sys.installed;
  info.replaceChildren();
  if (!sys.installed) return;
  const agent = sys.agent || {};
  // Pendant un changement, la case garde le choix en cours.
  const hide = $('service-hide-cursors');
  if (!hide.disabled) hide.checked = agent.hide_cursors ?? true;
  const auto = $('service-updates');
  if (!auto.disabled) auto.checked = agent.auto_update ?? false;
  if (agent.id && agent.status === 'connected') {
    const id = document.createElement('strong');
    id.className = 'big-id';
    id.textContent = formatId(agent.id);
    info.append('Numéro du service : ', id);
    if (agent.session) info.append(` · session en cours avec ${formatId(agent.session)}`);
    const p = agent.permissions;
    if (p && !(p.screen && p.input)) {
      info.append(' · autorisations de macOS manquantes : accordez-les à SynKeus dans Réglages Système → Confidentialité et sécurité.');
    }
  } else {
    info.textContent = agent.message || 'Service installé, en attente de connexion au serveur…';
  }
}

// Numéro du service système, dans la porte « Être aidé » : c'est celui
// à donner pour l'accès sans surveillance, distinct de celui de l'application.
function renderServiceId(sys) {
  const agent = (sys.installed && sys.agent) || {};
  $('service-id-block').hidden = !sys.installed;
  state.serviceInstalled = !!sys.installed;
  updateIntro();
  // Le dernier numéro connu reste affiché pendant une reconnexion.
  $('service-id').textContent = agent.id ? formatId(agent.id) : '— — —';
  $('copy-service-id').disabled = !agent.id;
  const connected = agent.status === 'connected';
  const line = $('service-id-state');
  line.hidden = connected && !agent.session;
  if (agent.session) line.textContent = `Session en cours avec ${formatId(agent.session)}.`;
  else if (!connected) line.textContent = agent.message || 'Service en attente de connexion au serveur…';
  $('service-id').classList.toggle('offline', !connected);
}

$('copy-service-id').addEventListener('click', async () => {
  const id = serviceState?.system?.agent?.id;
  if (!id) return;
  await navigator.clipboard.writeText(formatId(id));
  toast('Numéro du service copié.', 'info', 2500);
});

async function refreshService() {
  try {
    renderService(await invoke('get_service_state'));
  } catch (e) {
    console.warn('état des services', e);
  }
}

async function serviceAction(button, cmd, args, done) {
  button.disabled = true;
  try {
    renderService(await call(cmd, args));
    toast(done);
  } catch {
    // Erreur déjà affichée.
  } finally {
    button.disabled = false;
  }
}

$('session-service').addEventListener('click', (e) => {
  const enable = !serviceState?.session;
  serviceAction(e.currentTarget, 'set_session_service', { enabled: enable },
    enable ? 'SynKeus démarrera à chaque ouverture de session.' : 'Démarrage automatique supprimé.');
});
$('system-service').addEventListener('click', (e) => {
  const installed = serviceState?.system?.installed;
  serviceAction(e.currentTarget, installed ? 'uninstall_system_service' : 'install_system_service',
    installed ? undefined : { hideCursors: $('service-hide-cursors').checked, autoUpdate: $('service-updates').checked },
    installed ? 'Service système désinstallé. Son numéro est conservé pour une réinstallation.' : 'Service système installé.');
});
// Service déjà installé : le réglage s'y applique aussitôt. Sinon, il est
// transmis à l'installation.
function serviceSetting(id, cmd, arg, done) {
  $(id).addEventListener('change', async (e) => {
    if (!serviceState?.system?.installed) return;
    const box = e.currentTarget;
    const on = box.checked;
    box.disabled = true;
    try {
      await call(cmd, { [arg]: on });
      toast(on ? done[0] : done[1]);
    } catch {
      // Erreur déjà affichée.
      box.checked = !on;
    } finally {
      // L'état publié par le service ne suit qu'après son redémarrage.
      setTimeout(() => { box.disabled = false; refreshService(); }, 3000);
    }
  });
}
serviceSetting('service-hide-cursors', 'set_system_service_cursors', 'hide',
  ['Curseurs colorés cachés par le service système.', 'Curseurs colorés montrés par le service système.']);
serviceSetting('service-updates', 'set_system_service_updates', 'enabled',
  ['Le service système installera les mises à jour sans demander.', 'Le service système ne se mettra plus à jour seul.']);

// ---------------------------------------------------------------- mises à jour

const UPDATE_EVERY = 6 * 3600 * 1000;
const update = { supported: false, checked: 0, busy: false, dismissed: null };

function showUpdate(text, { button = null, later = false, percent = null, notes = '' } = {}) {
  $('update-banner').hidden = false;
  $('update-text').textContent = text;
  $('update-now').hidden = !button;
  $('update-now').textContent = button || '';
  $('update-later').hidden = !later;
  $('update-progress').hidden = percent === null;
  $('update-progress').value = percent ?? 0;
  $('update-notes').hidden = !notes;
  $('update-notes').textContent = notes;
}

// `asked` : demandé par la personne, qui attend une réponse dans tous les cas.
async function checkUpdate(asked = false) {
  if (!update.supported || update.busy) return;
  update.checked = Date.now();
  try {
    const found = await invoke('check_update');
    if (update.busy) return;
    if (found && (asked || found.version !== update.dismissed)) {
      update.version = found.version;
      const size = Math.max(1, Math.round(found.size / 1e6));
      showUpdate(`SynKeus ${found.version} est disponible (${size} Mo).`,
        { button: 'Mettre à jour', later: true, notes: found.notes });
    } else if (!found) {
      $('update-banner').hidden = true;
      if (asked) toast('SynKeus est à jour.');
    }
  } catch (e) {
    if (asked) toast(String(e), 'error');
    else console.warn('mise à jour', e);
  }
}

// À chaque connexion au serveur, au plus toutes les six heures.
function maybeCheckUpdate() {
  if (state.status === 'connected' && Date.now() - update.checked > UPDATE_EVERY) checkUpdate();
}
setInterval(maybeCheckUpdate, 60000);

async function installUpdate() {
  update.busy = true;
  showUpdate('Téléchargement de la mise à jour…', { percent: 0 });
  try {
    await call('install_update');
    // L'application se ferme d'elle-même, sauf sous Android, qui demande
    // d'abord confirmation.
    if (ANDROID) {
      showUpdate('Confirmez la mise à jour dans la fenêtre d\'Android.', { button: 'Recommencer', later: true });
    } else {
      showUpdate('SynKeus va se rouvrir…');
    }
  } catch {
    // Erreur déjà affichée.
    showUpdate('La mise à jour n\'a pas été installée.', { button: 'Réessayer', later: true });
  } finally {
    update.busy = false;
  }
}

function onUpdateEvent(e) {
  if (e.installed) {
    // Signalé une seule fois, même remis à plus tard.
    if (update.busy || update.restart) return;
    update.restart = true;
    showUpdate('Une nouvelle version de SynKeus vient d\'être installée.', { button: 'Redémarrer', later: true });
  } else if (update.busy) {
    if (e.percent < 100) showUpdate(`Téléchargement de la mise à jour : ${e.percent} %`, { percent: e.percent });
    else showUpdate(ANDROID ? 'Vérification…' : 'Installation : votre autorisation peut être demandée.');
  }
}

$('update-now').addEventListener('click', () => (update.restart ? call('restart') : installUpdate()));
$('update-later').addEventListener('click', () => {
  update.dismissed = update.version;
  $('update-banner').hidden = true;
});
$('update-check').addEventListener('click', async (e) => {
  const button = e.currentTarget;
  button.disabled = true;
  await checkUpdate(true);
  button.disabled = false;
});

// ---------------------------------------------------------------- autorisations (macOS)

function renderPermissions(p) {
  // Absentes ailleurs que sous macOS ; la carte disparaît une fois tout accordé.
  // Sous Android, elle reste : le partage de l'écran s'arrête quand on veut.
  $('permissions').hidden = !p || (!ANDROID && p.screen && p.input);
  if (!p) return;
  if (ANDROID) return renderAndroidPermissions(p);
  for (const which of ['screen', 'input']) {
    $(`perm-${which}`).hidden = p[which];
    $(`perm-${which}-state`).textContent = p[which] ? 'Accordée.' : 'Manquante : activez SynKeus dans la liste.';
  }
  state.permissionsMissing = !p.screen || !p.input;
  $('permissions-note').hidden = !state.permissionsMissing;
}

function renderAndroidPermissions(p) {
  $('perm-screen').hidden = p.screen;
  $('perm-screen').textContent = 'Partager maintenant';
  $('perm-screen-state').textContent = p.screen
    ? "L'écran est partagé, même quand SynKeus est caché. Pour l'arrêter : notification de SynKeus."
    : "Android vous le demandera au début de chaque session. Partagez-le dès maintenant pour qu'on puisse se connecter sans vous, avec le mot de passe d'accès.";
  $('perm-input').textContent = p.input ? 'Réglages' : 'Activer';
  $('perm-input-state').textContent = p.input
    ? 'Activé.'
    : "Dans les réglages d'accessibilité, activez « SynKeus : contrôle à distance ». Sans lui, on voit votre écran sans pouvoir y toucher.";
  $('permissions-note').hidden = p.input;
  // L'état change hors de l'application : à suivre tant qu'elle est ouverte.
  state.permissionsMissing = true;
}

async function refreshPermissions() {
  try {
    renderPermissions(await invoke('get_permissions'));
  } catch (e) {
    console.warn('autorisations', e);
  }
}

for (const which of ['screen', 'input']) {
  $(`perm-${which}`).addEventListener('click', async () => {
    if (which === 'screen' && !ANDROID) $('perm-restart-row').hidden = false;
    await call('ask_permission', { which });
  });
}
$('permissions-open').addEventListener('click', () => setView('settings'));
$('perm-restart').addEventListener('click', () => call('restart'));
setInterval(() => {
  if (state.permissionsMissing && document.visibilityState === 'visible') refreshPermissions();
}, 3000);

// Le numéro du service arrive quelques secondes après l'installation.
setInterval(() => {
  if (serviceState?.system?.installed && document.visibilityState === 'visible') refreshService();
}, 4000);
$('viewer-end').addEventListener('click', () => call('end_session'));
$('viewer-fullscreen').addEventListener('click', async () => {
  await appWindow.setFullscreen(!(await appWindow.isFullscreen()));
  focusStage();
});

// ---------------------------------------------------------------- démarrage

async function init() {
  await listen('synkeus', (e) => onEvent(e.payload));
  await listen('synkeus-update', (e) => onUpdateEvent(e.payload));
  await invoke('subscribe_frames', { channel: frames });
  await probeDecoders();
  if (!ANDROID) refreshService();
  refreshPermissions();
  const s = await invoke('get_state');
  $('version').textContent = s.version;
  $('update-state').textContent = `Version installée : ${s.version}`;
  update.supported = s.updates;
  $('updates').hidden = !s.updates;
  $('service-updates-row').hidden = !s.updates || MAC;
  applyConfig(s.config);
  const snap = s.snapshot;
  state.status = snap.status;
  state.statusMessage = snap.status_message;
  state.retrying = snap.retrying;
  state.myId = snap.my_id;
  state.session = snap.session;
  state.outgoing = snap.outgoing;
  state.outgoingSas = snap.outgoing_sas;
  render();
  state.book = s.address_book;
  renderBook();
  if (snap.incoming) {
    showIncoming(snap.incoming.request_id, snap.incoming.from_id, snap.incoming.sas, snap.incoming.from_name);
  }
  if (snap.certificate) showCertificate(snap.certificate);
  maybeCheckUpdate();
  if (!ANDROID && await invoke('update_failed')) {
    toast('La mise à jour n\'a pas pu être installée : la version précédente reste en place.', 'error', 15000);
  }
}

init().catch((e) => toast(`Erreur au démarrage : ${e}`, 'error', 15000));
