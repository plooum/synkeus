'use strict';

// Conversion du H.264 « Annex B » (codes de départ 00 00 01) envoyé par
// l'hôte vers le format « avc » (unités NAL précédées de leur longueur, avec
// un enregistrement avcC en description), que tous les moteurs web décodent
// avec WebCodecs : WebKitGTK n'accepte pas l'Annex B sans description.

const NAL_SPS = 7;
const NAL_PPS = 8;
const NAL_AUD = 9;

/** Découpe un flux Annex B en unités NAL (sans les codes de départ). */
function splitNals(data) {
  const nals = [];
  let start = -1;
  let i = 0;
  while (i + 2 < data.length) {
    if (data[i] === 0 && data[i + 1] === 0) {
      let sc = 0;
      if (data[i + 2] === 1) sc = 3;
      else if (data[i + 2] === 0 && i + 3 < data.length && data[i + 3] === 1) sc = 4;
      if (sc) {
        if (start >= 0) nals.push(data.subarray(start, i));
        i += sc;
        start = i;
        continue;
      }
    }
    i++;
  }
  if (start >= 0) nals.push(data.subarray(start));
  return nals.filter((n) => n.length > 0);
}

const hex2 = (n) => n.toString(16).padStart(2, '0');

/**
 * Convertit une image Annex B. Renvoie `{ data, config }` : `data` au format
 * avc ; `config` (pour `VideoDecoder.configure`) seulement si l'image porte
 * des SPS/PPS (image clé).
 */
function annexBToAvc(annexB) {
  const nals = splitNals(annexB);
  let sps = null;
  let pps = null;
  const body = [];
  for (const nal of nals) {
    const type = nal[0] & 0x1f;
    if (type === NAL_SPS) sps = nal;
    else if (type === NAL_PPS) pps = nal;
    else if (type !== NAL_AUD) body.push(nal);
  }
  const size = body.reduce((n, nal) => n + 4 + nal.length, 0);
  const data = new Uint8Array(size);
  const view = new DataView(data.buffer);
  let at = 0;
  for (const nal of body) {
    view.setUint32(at, nal.length);
    data.set(nal, at + 4);
    at += 4 + nal.length;
  }
  let config = null;
  if (sps && pps && sps.length >= 4) {
    const avcc = new Uint8Array(11 + sps.length + pps.length);
    avcc.set([1, sps[1], sps[2], sps[3], 0xff, 0xe1, sps.length >> 8, sps.length & 0xff]);
    avcc.set(sps, 8);
    const p = 8 + sps.length;
    avcc.set([1, pps.length >> 8, pps.length & 0xff], p);
    avcc.set(pps, p + 3);
    config = {
      codec: `avc1.${hex2(sps[1])}${hex2(sps[2])}${hex2(sps[3])}`,
      description: avcc,
      optimizeForLatency: true,
    };
  }
  return { data, config };
}

/** Les deux configurations décrivent-elles le même flux ? */
function sameConfig(a, b) {
  if (!a || !b || a.codec !== b.codec || a.description.length !== b.description.length) return false;
  return a.description.every((v, i) => v === b.description[i]);
}
