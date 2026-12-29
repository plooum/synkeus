'use strict';

// Première configuration du serveur : code, réponses, puis ce qu'il faut noter.

const $ = (id) => document.getElementById(id);

async function post(path, body) {
  let r;
  try {
    r = await fetch(path, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
  } catch {
    throw new Error('serveur injoignable');
  }
  const data = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(data.erreur || 'requête refusée');
  return data;
}

// Envoie un formulaire en montrant son erreur, bouton bloqué pendant l'attente.
function onSubmit(form, error, action) {
  $(form).addEventListener('submit', async (e) => {
    e.preventDefault();
    const button = $(form).querySelector('[type=submit]');
    $(error).hidden = true;
    button.disabled = true;
    try {
      await action();
    } catch (err) {
      $(error).textContent = `${err.message.charAt(0).toUpperCase()}${err.message.slice(1)}.`;
      $(error).hidden = false;
    }
    button.disabled = false;
  });
}

function show(step) {
  for (const id of ['step-code', 'step-form', 'step-done']) $(id).hidden = id !== step;
  scrollTo(0, 0);
}

function certificate() {
  return document.querySelector('[name=certificat]:checked').value;
}

function showCertificate() {
  $('files').hidden = certificate() !== 'fichiers';
  $('proxy-note').hidden = certificate() !== 'proxy';
}

onSubmit('code-form', 'code-error', async () => {
  const { proxy } = await post('api/installation/code', { code: $('code').value });
  // Sans port dans l'adresse, l'application prendrait le 8443.
  $('address').value = location.port ? location.host : `${location.hostname}:443`;
  if (proxy) document.querySelector('[value=proxy]').checked = true;
  showCertificate();
  show('step-form');
});

for (const radio of document.querySelectorAll('[name=certificat]')) radio.addEventListener('change', showCertificate);

onSubmit('step-form', 'form-error', async () => {
  const files = certificate() === 'fichiers';
  const read = async (id) => (files && $(id).files[0] ? $(id).files[0].text() : '');
  const saved = await post('api/installation', {
    code: $('code').value,
    adresse: $('address').value,
    certificat: certificate(),
    cert: await read('cert'),
    cle: await read('key'),
    admin: $('admin').value,
    client: $('client').value,
  });
  done(saved);
});

function done(saved) {
  const rows = [
    ['Adresse du serveur, dans les applications', saved.adresse],
    ['Mot de passe des applications', saved.client || 'celui que vous avez choisi'],
    ['Mot de passe d’administration', saved.admin || 'celui que vous avez choisi'],
  ];
  if (saved.empreinte) rows.push(['Empreinte du certificat, à comparer à la première connexion', saved.empreinte]);
  $('summary').replaceChildren(...rows.flatMap(([title, value]) => {
    const [dt, dd] = [document.createElement('dt'), document.createElement('dd')];
    dt.textContent = title;
    dd.textContent = value;
    return [dt, dd];
  }));
  $('copy').addEventListener('click', async () => {
    await navigator.clipboard.writeText(rows.map(([title, value]) => `${title} : ${value}`).join('\n'));
    $('copy').textContent = 'Copié';
    setTimeout(() => { $('copy').textContent = 'Tout copier'; }, 2000);
  });
  if (certificate() !== 'auto') $('open').href = `https://${saved.adresse}/`;
  $('next').textContent = certificate() === 'proxy'
    ? 'Dernière étape : faites pointer votre proxy vers ce serveur, en HTTP.'
    : 'Dernière étape : ouvrez ce port sur votre box ou chez votre hébergeur, si ce n’est pas déjà fait.';
  for (const id of ['admin', 'client', 'code']) $(id).value = '';
  show('step-done');
}
