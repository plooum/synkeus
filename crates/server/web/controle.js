// Prise en main depuis le navigateur (contrôleur seul).
//
// Le navigateur se connecte au serveur comme un appareil Synkeus (sa
// connexion au tableau de bord tient lieu de mot de passe du serveur), puis
// suit le même protocole que l'application : demande, négociation des clés
// de bout en bout (module WebAssembly, mêmes calculs que l'application),
// vidéo H.264 décodée par WebCodecs (ou JPEG), souris et clavier.

import init, { Negotiation } from './wasm/synkeus_web.js';

const $ = (id) => document.getElementById(id);
const PROTOCOL = 2;
const FRAME_JPEG = 1;
const FRAME_H264 = 5;
const FILE_OFFER = 2;
const H264_PROBE = 'avc1.42E033';

const REFUSALS = {
  offline: "Cet appareil n'est pas connecté au serveur.",
  busy: "Cet appareil est déjà en session ou en attente d'une réponse.",
  declined: 'La demande a été refusée.',
  wrong_password: "Mot de passe d'accès incorrect.",
  timeout: "Personne n'a répondu à la demande.",
  self_connect: 'Vous ne pouvez pas prendre la main sur votre propre appareil.',
  too_many_attempts: "Trop de tentatives : l'accès sans surveillance est suspendu 10 minutes.",
  handshake_failed: "Le chiffrement de bout en bout n'a pas pu être établi.",
  password_required: "Cet appareil n'accepte que l'accès sans surveillance : saisissez son mot de passe d'accès.",
};
const ENDINGS = {
  ended: 'Session terminée.',
  peer_ended: "L'autre utilisateur a mis fin à la session.",
  peer_disconnected: "L'autre appareil s'est déconnecté.",
};

let version = '';
let socket = null;
let negotiation = null;
let session = null; // clés de la session (module WebAssembly)
let inSession = false;
let target = '';
let peerName = '';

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

function toast(text, kind = '', ms = 6000) {
  const el = document.createElement('div');
  el.className = `toast ${kind}`;
  el.textContent = text;
  $('toasts').append(el);
  setTimeout(() => el.remove(), ms);
}

function show(view) {
  for (const id of ['need-login', 'setup', 'progress', 'message']) $(id).hidden = id !== view;
  const viewing = view === 'viewer';
  document.body.classList.toggle('viewing', viewing);
  $('stage').hidden = !viewing;
  $('viewer-title').hidden = !viewing;
  $('viewer-actions').hidden = !viewing;
  if (!viewing) {
    $('viewer-info').textContent = '';
    document.title = 'SynKeus — prendre la main';
  }
}

function progress(title, text) {
  $('progress-title').textContent = title;
  $('progress-text').textContent = text || '';
  show('progress');
}

function finish(title, text) {
  closeSocket();
  resetVideo();
  if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
  $('message-title').textContent = title;
  $('message-text').textContent = text || '';
  show('message');
}

// Clé de cet appareil, gardée par le navigateur : son numéro reste le même.
function deviceKey() {
  let key = localStorage.getItem('synkeus-cle-appareil');
  if (!key || !/^[0-9a-f]{64}$/.test(key)) {
    const bytes = crypto.getRandomValues(new Uint8Array(32));
    key = Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('');
    localStorage.setItem('synkeus-cle-appareil', key);
  }
  return key;
}

// ---------------------------------------------------------------- serveur

function send(msg) {
  if (socket && socket.readyState === WebSocket.OPEN) socket.send(JSON.stringify(msg));
}

function sendHandshake(json) {
  send({ type: 'peer', msg: { handshake: JSON.parse(json) } });
}

// Message chiffré pour l'hôte (JSON d'un PeerMsg).
function sendPeer(json) {
  if (!session || !inSession) return;
  send({ type: 'peer', msg: { sealed: session.sealText(typeof json === 'string' ? json : JSON.stringify(json)) } });
}

function closeSocket() {
  inSession = false;
  if (session) session.free();
  if (negotiation) negotiation.free();
  session = null;
  negotiation = null;
  if (socket) {
    socket.onclose = null;
    socket.onmessage = null;
    socket.close();
  }
  socket = null;
}

function connect(password, name) {
  closeSocket();
  progress('Connexion au serveur…');
  const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/client`);
  ws.binaryType = 'arraybuffer';
  socket = ws;
  ws.onopen = () => send({
    type: 'hello',
    protocol: PROTOCOL,
    device_key: deviceKey(),
    server_password: null,
    client_version: `web ${version}`,
    name,
  });
  ws.onmessage = (e) => {
    if (typeof e.data === 'string') serverMsg(JSON.parse(e.data), password, name);
    else binary(new Uint8Array(e.data));
  };
  ws.onclose = () => {
    socket = null;
    finish('Connexion perdue', inSession ? 'La connexion au serveur a été coupée : session terminée.' : 'La connexion au serveur a été coupée.');
  };
}

function serverMsg(msg, password, name) {
  switch (msg.type) {
    case 'welcome': {
      negotiation = new Negotiation(msg.id, target, password || undefined, name);
      send({ type: 'connect_request', target_id: target });
      sendHandshake(negotiation.start);
      progress('Demande envoyée', `Ce navigateur porte le numéro ${formatId(msg.id)}. Négociation du chiffrement avec ${formatId(target)}…`);
      break;
    }
    case 'error': {
      const text = {
        bad_server_password: 'Votre connexion au tableau de bord a expiré : reconnectez-vous.',
        replaced: 'Ce navigateur a ouvert une autre prise en main dans un autre onglet.',
        rate_limited: 'Patientez quelques secondes avant une nouvelle demande.',
        protocol_mismatch: `Version incompatible avec le serveur : ${msg.message}.`,
      }[msg.code] || `Erreur du serveur : ${msg.message}.`;
      if (inSession || negotiation || ['bad_server_password', 'replaced', 'protocol_mismatch'].includes(msg.code)) {
        finish('Prise en main impossible', text);
      } else {
        toast(text, 'error');
      }
      break;
    }
    case 'incoming_request':
      // Le client web ne fait que contrôler.
      send({ type: 'connect_response', request_id: msg.request_id, accepted: false, reason: 'declined' });
      break;
    case 'connect_refused':
      finish('Demande refusée', REFUSALS[msg.reason] || 'La demande a été refusée.');
      break;
    case 'session_started':
      startSession();
      break;
    case 'session_ended':
      finish('Session terminée', ENDINGS[msg.reason] || 'Session terminée.');
      break;
    case 'peer':
      peerEnvelope(msg.msg);
      break;
  }
}

function peerEnvelope(env) {
  if (env.handshake && env.handshake.step === 'reply' && negotiation) {
    const reply = JSON.stringify(env.handshake);
    const withPassword = negotiation.wantsPassword;
    if (withPassword && !env.handshake.password) {
      send({ type: 'cancel_request' });
      finish('Demande annulée', "L'appareil distant n'a pas demandé le mot de passe d'accès (accès sans surveillance désactivé, ou réponse modifiée en route). Pour demander l'accord de la personne, laissez ce champ vide et comparez le code de sécurité.");
      return;
    }
    if (withPassword) progress('Vérification du mot de passe…', 'Calcul de la clé d\'accès (quelques secondes).');
    // Laisse l'affichage se faire avant le calcul Argon2.
    setTimeout(() => {
      const neg = negotiation;
      negotiation = null;
      if (!neg) return;
      try {
        session = neg.finish(reply);
      } catch (err) {
        console.warn('négociation', err);
        send({ type: 'cancel_request' });
        finish('Prise en main impossible', "Le chiffrement de bout en bout n'a pas pu être établi.");
        return;
      } finally {
        neg.free();
      }
      sendHandshake(session.reveal);
      peerName = session.peerName;
      const who = peerName ? `${peerName} (${formatId(target)})` : formatId(target);
      if (session.password) {
        progress('Connexion…', `Accès sans surveillance à ${who} : mot de passe vérifié.`);
      } else {
        progress('En attente de la réponse', `La personne devant ${who} doit accepter votre demande.`);
        $('sas').textContent = session.sas;
        $('sas-box').hidden = false;
      }
    }, 30);
    return;
  }
  if (typeof env.sealed === 'string' && session) {
    const json = session.openText(env.sealed);
    if (json === undefined) return cryptoFailure();
    peerMsg(JSON.parse(json));
  }
}

function cryptoFailure() {
  send({ type: 'end_session' });
  finish('Session interrompue', 'Message altéré ou illisible reçu : session interrompue par sécurité.');
}

async function startSession() {
  if (!session) return;
  inSession = true;
  $('sas-box').hidden = true;
  const who = peerName ? `${peerName} (${formatId(target)})` : formatId(target);
  $('viewer-title').textContent = `Contrôle de ${who}`;
  document.title = `${peerName || formatId(target)} — Synkeus`;
  show('viewer');
  $('stage-wait').hidden = false;
  $('stage').focus();
  const codecs = [];
  try {
    if (typeof VideoDecoder !== 'undefined') {
      const { supported } = await VideoDecoder.isConfigSupported({ codec: H264_PROBE, optimizeForLatency: true });
      if (supported) codecs.push('h264');
    }
  } catch (err) {
    console.warn('WebCodecs', err);
  }
  sendPeer({ type: 'video_support', codecs, cursor: true });
}

function peerMsg(msg) {
  switch (msg.type) {
    case 'screen_info':
      screenSize = `${msg.width} × ${msg.height}`;
      showVideoInfo();
      break;
    case 'host_error':
      toast(`Ordinateur distant : ${msg.message}`, 'error', 10000);
      break;
    case 'cursor':
      remoteCursor = msg;
      updateRemoteCursor();
      break;
    case 'cursor_shape':
      addCursorShape(msg);
      break;
    case 'chat':
      toast(`Message de ${msg.from || peerName || formatId(target)} : ${String(msg.text).slice(0, 4000)}`, '', 15000);
      break;
    case 'controllers':   // plusieurs contrôleurs : le curseur des autres
      pointers.update(msg.you, msg.list);
      break;
  }
}

function binary(data) {
  if (!session || !inSession) return;
  const plain = session.openBinary(data);
  if (plain === undefined) return cryptoFailure();
  if (plain[0] === FRAME_H264 && plain.length > 6) {
    const key = (plain[1] & 1) === 1;
    const seq = new DataView(plain.buffer, plain.byteOffset + 2, 4).getUint32(0);
    if (acceptFrame(key, seq)) decodeH264(plain, key);
    else requestKeyframe();
  } else if (plain[0] === FRAME_JPEG) {
    setCodec('JPEG');
    pendingJpeg = plain.subarray(1);
    if (!drawingJpeg) drawJpegs();
  } else if (plain[0] === FILE_OFFER && plain.length >= 9) {
    // Pas de réception de fichiers dans le navigateur : refus poli.
    const id = new DataView(plain.buffer, plain.byteOffset + 1, 8).getBigUint64(0);
    sendPeer(`{"type":"file_reject","id":${id.toString()}}`);
    toast("L'ordinateur distant a voulu envoyer un fichier : impossible depuis le navigateur.");
  }
}

// ---------------------------------------------------------------- écran distant

const canvas = $('screen');
// Curseurs des autres contrôleurs (session à plusieurs).
const pointers = createSynkeusPointers($('stage'), canvas);
const ctx = canvas.getContext('2d', { alpha: false });
let pendingJpeg = null;
let drawingJpeg = false;
let screenSize = '';
let videoCodec = '';

function showVideoInfo() {
  $('viewer-info').textContent = [screenSize, videoCodec, session && `🔒 ${session.sas}`].filter(Boolean).join(' · ');
}

function setCodec(name) {
  if (videoCodec !== name) {
    videoCodec = name;
    showVideoInfo();
  }
}

function paint(image, width, height) {
  if (canvas.width !== width || canvas.height !== height) {
    canvas.width = width;
    canvas.height = height;
    zoomer.refresh();
    updateRemoteCursor();
  }
  ctx.drawImage(image, 0, 0);
  $('stage-wait').hidden = true;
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

// Continuité des images H.264 : après une image perdue (abandonnée par le
// serveur), on attend la prochaine image clé, demandée à l'hôte.
let expectedSeq = null;
let needKey = false;
let lastKeyRequest = 0;

function acceptFrame(key, seq) {
  if (key || (!needKey && expectedSeq === seq)) {
    needKey = false;
    expectedSeq = (seq + 1) >>> 0;
    return true;
  }
  needKey = true;
  return false;
}

function requestKeyframe() {
  waitingKey = true;
  needKey = true;
  const now = performance.now();
  if (now - lastKeyRequest < 500) return; // au plus deux fois par seconde
  lastKeyRequest = now;
  sendPeer({ type: 'keyframe_request' });
}

let decoder = null;
let decoderConfig = null;
let waitingKey = true;
let timestamp = 0;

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

function decodeH264(bytes, key) {
  if (!decoder) {
    decoder = newDecoder();
    waitingKey = true;
  }
  if (!key && (waitingKey || decoder.decodeQueueSize > 6)) {
    // Image inutilisable seule, ou décodeur débordé : on saute jusqu'à la
    // prochaine image clé.
    requestKeyframe();
    return;
  }
  const { data, config } = annexBToAvc(bytes.subarray(6));
  if (config && !sameConfig(config, decoderConfig)) {
    decoder.configure(config);
    decoderConfig = config;
  }
  if (!decoderConfig) {
    requestKeyframe();
    return;
  }
  waitingKey = false;
  setCodec('H.264');
  decoder.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp: (timestamp += 66_667), data }));
}

function resetVideo() {
  if (decoder && decoder.state !== 'closed') decoder.close();
  decoder = null;
  decoderConfig = null;
  waitingKey = true;
  expectedSeq = null;
  needKey = false;
  pendingJpeg = null;
  screenSize = '';
  videoCodec = '';
  pointers.clear();
  cursorShapes.clear();
  remoteCursor = null;
  remoteCursorEl.hidden = true;
  delete remoteCursorEl.dataset.shape;
  canvas.style.cursor = 'default';
  zoomer.reset();
  releaseAll(false);
}

// ---------------------------------------------------------------- curseur distant
//
// La capture ne contient pas le curseur : l'hôte envoie sa position et sa
// forme. Le curseur local prend la forme du curseur distant ; quand la souris
// locale ne bouge pas, le curseur distant est dessiné à sa position.

const remoteCursorEl = $('remote-cursor');
const cursorShapes = new Map();
let remoteCursor = null;
let pointerOverScreen = false;
let lastLocalMove = 0;
let cursorTimer = 0;
const LOCAL_DRIVE_MS = 600;

function addCursorShape(e) {
  const raw = atob(e.rgba);
  if (raw.length !== e.width * e.height * 4) return;
  const pixels = new Uint8ClampedArray(raw.length);
  for (let i = 0; i < raw.length; i++) pixels[i] = raw.charCodeAt(i);
  const c = document.createElement('canvas');
  c.width = e.width;
  c.height = e.height;
  c.getContext('2d').putImageData(new ImageData(pixels, e.width, e.height), 0, 0);
  cursorShapes.set(e.id, { canvas: c, url: c.toDataURL(), hotX: e.hot_x, hotY: e.hot_y });
  if (remoteCursor?.shape === e.id) updateRemoteCursor();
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
  const stage = $('stage').getBoundingClientRect();
  const scale = r.width / canvas.width;
  if (remoteCursorEl.dataset.shape !== String(remoteCursor.shape)) {
    remoteCursorEl.width = shape.canvas.width;
    remoteCursorEl.height = shape.canvas.height;
    remoteCursorEl.getContext('2d').drawImage(shape.canvas, 0, 0);
    remoteCursorEl.dataset.shape = String(remoteCursor.shape);
  }
  // La scène défile quand l'écran est zoomé : position dans son contenu.
  const left = r.left - stage.left + $('stage').scrollLeft + remoteCursor.x * r.width - shape.hotX * scale;
  const top = r.top - stage.top + $('stage').scrollTop + remoteCursor.y * r.height - shape.hotY * scale;
  remoteCursorEl.style.transform = `translate(${left}px, ${top}px) scale(${scale})`;
  remoteCursorEl.hidden = false;
}

function localPointerMoved() {
  pointerOverScreen = true;
  lastLocalMove = performance.now();
  remoteCursorEl.hidden = true;
  clearTimeout(cursorTimer);
  cursorTimer = setTimeout(updateRemoteCursor, LOCAL_DRIVE_MS + 20);
}

canvas.addEventListener('mouseleave', () => {
  pointerOverScreen = false;
  updateRemoteCursor();
});
window.addEventListener('resize', updateRemoteCursor);
$('stage').addEventListener('scroll', updateRemoteCursor);

// ---------------------------------------------------------------- zoom

const zoomer = createSynkeusZoom($('stage'), canvas, () => {
  $('zoom-fit').textContent = zoomer.label();
  updateRemoteCursor();
});
for (const [id, dir] of [['zoom-out', -1], ['zoom-fit', 0], ['zoom-in', 1]]) {
  $(id).addEventListener('click', () => {
    zoomer.step(dir);
    $('stage').focus();
  });
}

// ---------------------------------------------------------------- souris et clavier

const input = (msg) => sendPeer(msg);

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
  $('stage').focus();
  const pos = position(e);
  if (pos) input({ type: 'mouse_move', ...pos });
  pressedButtons.add(button);
  input({ type: 'mouse_button', button, down: true });
});
window.addEventListener('mouseup', (e) => {
  const button = BUTTONS[e.button];
  if (!button || !pressedButtons.delete(button)) return;
  input({ type: 'mouse_button', button, down: false });
});
canvas.addEventListener('contextmenu', (e) => e.preventDefault());

const wheelLines = { x: 0, y: 0 };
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

const pressedKeys = new Map(); // code → key
function onKey(e, down) {
  if (!inSession || e.isComposing) return;
  e.preventDefault();
  e.stopPropagation();
  if (down) {
    // La répétition automatique est produite par l'ordinateur distant.
    if (e.repeat) return;
    pressedKeys.set(e.code, e.key);
    input({ type: 'key', key: e.key, code: e.code, down: true });
  } else {
    const key = pressedKeys.get(e.code) ?? e.key;
    pressedKeys.delete(e.code);
    input({ type: 'key', key, code: e.code, down: false });
  }
}
document.addEventListener('keydown', (e) => onKey(e, true), true);
document.addEventListener('keyup', (e) => onKey(e, false), true);

// Rien ne doit rester enfoncé quand la page perd le focus.
function releaseAll(send = true) {
  if (send) {
    for (const [code, key] of pressedKeys) input({ type: 'key', key, code, down: false });
    for (const button of pressedButtons) input({ type: 'mouse_button', button, down: false });
  }
  pressedKeys.clear();
  pressedButtons.clear();
}
window.addEventListener('blur', () => inSession && releaseAll());

$('cad').addEventListener('click', () => {
  const keys = [['Control', 'ControlLeft'], ['Alt', 'AltLeft'], ['Delete', 'Delete']];
  for (const [key, code] of keys) input({ type: 'key', key, code, down: true });
  for (const [key, code] of keys.reverse()) input({ type: 'key', key, code, down: false });
  $('stage').focus();
});

// Plein écran : le clavier est alors réservé à l'ordinateur distant (Échap
// compris, là où le navigateur le permet ; un appui long sur Échap sort).
$('fullscreen').addEventListener('click', async () => {
  if (document.fullscreenElement) return document.exitFullscreen();
  try {
    await $('stage').requestFullscreen();
    await navigator.keyboard?.lock?.();
  } catch (err) {
    console.warn('plein écran', err);
  }
  $('stage').focus();
});
document.addEventListener('fullscreenchange', () => {
  $('fullscreen').textContent = document.fullscreenElement ? 'Quitter le plein écran' : 'Plein écran';
  if (!document.fullscreenElement) navigator.keyboard?.unlock?.();
  updateRemoteCursor();
});

$('end').addEventListener('click', () => {
  send({ type: 'end_session' });
  finish('Session terminée', 'Vous avez mis fin à la session.');
});

$('cancel').addEventListener('click', () => {
  send({ type: 'cancel_request' });
  closeSocket();
  show('setup');
});

$('again').addEventListener('click', () => show('setup'));

// ---------------------------------------------------------------- démarrage

$('setup-form').addEventListener('submit', (e) => {
  e.preventDefault();
  target = $('target').value.replace(/\D/g, '');
  if (!target) return;
  const name = $('my-name').value.trim() || 'Navigateur web';
  localStorage.setItem('synkeus-nom', name);
  history.replaceState(null, '', `#${target}`);
  const password = $('access-password').value;
  $('access-password').value = '';
  $('sas-box').hidden = true;
  peerName = '';
  connect(password, name);
});

window.addEventListener('pagehide', () => {
  if (inSession) send({ type: 'end_session' });
});

async function start() {
  const [, r] = await Promise.all([init(), fetch('api/session', { cache: 'no-store' })]);
  const s = await r.json();
  version = s.version;
  if (!s.connecte) return show('need-login');
  $('my-name').value = localStorage.getItem('synkeus-nom') || 'Navigateur web';
  $('target').value = formatId(location.hash.slice(1));
  show('setup');
  ($('target').value ? $('go') : $('target')).focus();
}

start().catch((err) => {
  console.error(err);
  $('message-title').textContent = 'Chargement impossible';
  $('message-text').textContent = "Ce navigateur ne peut pas exécuter le client web de SynKeus (WebAssembly).";
  show('message');
});
