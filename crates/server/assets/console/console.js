// MirrorSelf web console. Reads the home through the /v1 REST API with a
// signed-in session or the API token; every read lands in the audit log like any other client's.
//
// Everything from the API is inserted as text (h() never parses HTML): titles,
// file text and merchant names come from imported files and are data.
'use strict';

// ---------- DOM helpers ----------

function h(tag, attrs, ...kids) {
  const el = document.createElement(tag);
  setAttrs(el, attrs);
  append(el, kids);
  return el;
}

const SVG_NS = 'http://www.w3.org/2000/svg';
function s(tag, attrs, ...kids) {
  const el = document.createElementNS(SVG_NS, tag);
  setAttrs(el, attrs);
  append(el, kids);
  return el;
}

function setAttrs(el, attrs) {
  if (!attrs) return;
  for (const [k, v] of Object.entries(attrs)) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith('on') && typeof v === 'function') el.addEventListener(k.slice(2), v);
    else if (k === 'text') el.textContent = String(v);
    else if (k === 'class') el.setAttribute('class', v);
    else el.setAttribute(k, v === true ? '' : String(v));
  }
}

function append(el, kids) {
  for (const kid of kids.flat(Infinity)) {
    if (kid === null || kid === undefined || kid === false) continue;
    el.append(kid instanceof Node ? kid : document.createTextNode(String(kid)));
  }
}

const $ = (sel, root = document) => root.querySelector(sel);

// ---------- token and API ----------

const TOKEN_KEY = 'mirrorself.token';
const tokenStore = {
  get() {
    try { return sessionStorage.getItem(TOKEN_KEY) || localStorage.getItem(TOKEN_KEY); } catch { return null; }
  },
  set(token, remember) {
    try {
      sessionStorage.setItem(TOKEN_KEY, token);
      if (remember) localStorage.setItem(TOKEN_KEY, token);
    } catch { /* storage unavailable: the token lives in memory only */ }
  },
  clear() {
    try { sessionStorage.removeItem(TOKEN_KEY); localStorage.removeItem(TOKEN_KEY); } catch { /* ignore */ }
  },
};

let token = null;
/** A session of somebody signed in with Google, as opposed to the API token. */
const isSession = (t) => Boolean(t) && t.startsWith('mss_');

class Unauthorized extends Error {}

// Behind a sign-in page (docs/public-access.md), an expired sign-in turns a
// request into a redirect the content security policy stops.
const UNREACHABLE = 'Could not reach MirrorSelf. Reload the page; if it opens with a sign-in page, sign in again.';

async function api(path, opts = {}) {
  const used = token;
  const headers = { Authorization: `Bearer ${used}` };
  if (opts.body !== undefined) headers['Content-Type'] = 'application/json';
  const res = await fetch(`/v1/${path}`, {
    method: opts.method || (opts.body !== undefined ? 'POST' : 'GET'),
    headers,
    body: opts.body !== undefined ? JSON.stringify(opts.body) : undefined,
  }).catch(() => { throw new Error(UNREACHABLE); });
  if (res.status === 401) {
    // Of several requests that fail together the first signs out; and a late
    // answer about an old token says nothing of a new one.
    if (used === token) signOut(isSession(used) ? 'Your session has ended. Sign in again.' : 'The token was not accepted. Sign in again.');
    throw new Unauthorized('unauthorized');
  }
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(data.error || `${res.status} ${res.statusText}`);
  return data;
}

/** Sends one file to be stored and processed, like `mirrorself import auto`. */
async function sendFile(file) {
  const res = await fetch('/v1/upload', {
    method: 'POST',
    headers: {
      Authorization: `Bearer ${token}`,
      'Content-Type': 'application/octet-stream',
      'X-File-Name': encodeURIComponent(file.name || 'file'),
    },
    body: file,
  }).catch(() => { throw new Error(UNREACHABLE); });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(data.error || (res.status === 413 ? 'the file is too large to send this way' : `${res.status} ${res.statusText}`));
  const r = data.recognition;
  const parts = [data.created ? 'stored' : 'already here'];
  if (r && r.recognised === true) {
    parts.push(r.as === 'imaging_study' ? 'an imaging study' : `a checkup report with ${Number(r.results) || 0} values`);
    if (r.as !== 'imaging_study' && Number(r.pending_review)) parts.push(`${Number(r.pending_review)} more to review`);
  }
  const problem = (data.errors || [])[0];
  return { text: parts.join(', ') + (problem ? `; processing reported: ${problem.error || problem.status}` : ''), ok: !problem };
}

async function downloadRaw(rawId, fallbackName) {
  const res = await fetch(`/v1/raw/${encodeURIComponent(rawId)}`, { headers: { Authorization: `Bearer ${token}` } });
  if (!res.ok) { alert(`Could not fetch the original (${res.status}).`); return; }
  const disposition = res.headers.get('Content-Disposition') || '';
  const match = /filename="([^"]*)"/.exec(disposition);
  const url = URL.createObjectURL(await res.blob());
  const a = h('a', { href: url, download: (match && match[1]) || fallbackName || 'original' });
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 30000);
}

// ---------- formatting ----------

const UNIT_LABELS = {
  '/min': 'bpm', '{steps}': 'steps', 'u[IU]/mL': 'µIU/mL', '10*9/L': '×10⁹/L', '10*12/L': '×10¹²/L',
  'mL/min/{1.73_m2}': 'mL/min/1.73m²', '{count}': '', 'mL/(kg.min)': 'mL/kg·min', '%': '%',
};
const unitLabel = (u) => (u in UNIT_LABELS ? UNIT_LABELS[u] : (u || ''));

function fmtNumber(v, digits) {
  if (v === null || v === undefined || Number.isNaN(Number(v))) return '–';
  const n = Number(v);
  const max = digits !== undefined ? digits : Math.abs(n) >= 1000 ? 0 : Math.abs(n) >= 100 ? 1 : 2;
  return n.toLocaleString(undefined, { maximumFractionDigits: max });
}

function fmtDuration(min) {
  const total = Math.round(Number(min));
  const hrs = Math.floor(total / 60);
  const mins = total % 60;
  return hrs ? `${hrs}h ${String(mins).padStart(2, '0')}m` : `${mins} min`;
}

/** A value with its unit; minutes of 60 and over read as hours. */
function fmtValue(v, unit) {
  if (v === null || v === undefined) return '–';
  if (unit === 'min' && Math.abs(v) >= 60) return fmtDuration(v);
  const u = unitLabel(unit);
  return u ? `${fmtNumber(v)} ${u}` : fmtNumber(v);
}

/** A number with a decimal point and no grouping, never rounded, whatever the browser's language. */
function plainNumber(v) {
  const text = String(v);
  return text.includes('e') ? Number(v).toLocaleString('en-US', { useGrouping: false, maximumFractionDigits: 20 }) : text;
}

/**
 * A lab value as its report printed it (4.20, not 4.2). One without printed text, such as a value
 * a person corrected, is a plain number: the range beside it is printed text, and 1.480 next to
 * 130-175 would be another result.
 */
const labValue = (r) => (r.value !== null && r.value !== undefined ? `${r.value_as_printed || plainNumber(r.value)} ${unitLabel(r.unit)}`.trim() : r.value_text || '–');

function fmtMoney(amount, currency) {
  const n = Number(amount);
  const sym = currency === 'CNY' ? '¥' : currency ? `${currency} ` : '';
  return `${n < 0 ? '−' : ''}${sym}${Math.abs(n).toLocaleString(undefined, { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`;
}

function parseDay(d) {
  const [y, m, dd] = d.slice(0, 10).split('-').map(Number);
  return new Date(y, m - 1, dd);
}
const dayNumber = (d) => {
  const [y, m, dd] = d.slice(0, 10).split('-').map(Number);
  return Math.round(Date.UTC(y, m - 1, dd) / 86400000);
};
const dayFromNumber = (n) => new Date(n * 86400000).toISOString().slice(0, 10);

function fmtDate(d, opts) {
  if (!d) return '–';
  return parseDay(d).toLocaleDateString(undefined, opts || { year: 'numeric', month: 'short', day: 'numeric' });
}
const fmtDay = (d) => fmtDate(d, { weekday: 'short', year: 'numeric', month: 'short', day: 'numeric' });
const fmtRange = (a, b) => (a && b ? (a === b ? fmtDate(a) : `${fmtDate(a)} – ${fmtDate(b)}`) : '–');

function fmtTime(iso) {
  if (!iso) return '';
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? '' : d.toLocaleTimeString(undefined, { hour: '2-digit', minute: '2-digit' });
}
function fmtStamp(iso) {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleString(undefined, { dateStyle: 'medium', timeStyle: 'short' });
}

const zText = (z) => (z === null || z === undefined ? '' : `z ${z > 0 ? '+' : ''}${fmtNumber(z, 1)}`);

const label = (s) => String(s).replace(/_/g, ' ').replace(/^./, (c) => c.toUpperCase());

// ---------- shared pieces ----------

function notes(list) {
  if (!list || !list.length) return null;
  return h('div', { class: 'notes' }, list.map((n) => h('p', { text: n })));
}

function pageHead(title, sub) {
  return [h('h1', { text: title }), sub ? h('p', { class: 'sub', text: sub }) : null];
}

function table(columns, rows, opts = {}) {
  return h('div', { class: 'table-wrap' },
    h('table', { class: opts.class || null },
      h('thead', null, h('tr', null, columns.map((c) => h('th', { class: c.num ? 'num' : null, text: c.title })))),
      h('tbody', null, rows.map((r) => h('tr', null, columns.map((c) => {
        const v = c.value(r);
        return h('td', { class: c.num ? 'num' : c.class || null }, v);
      }))))));
}

function seg(options, current, onPick) {
  return h('div', { class: 'seg', role: 'group' }, options.map(([value, text]) =>
    h('button', { type: 'button', class: value === current ? 'on' : null, 'aria-pressed': value === current ? 'true' : 'false', text, onclick: () => onPick(value) })));
}

function rawIdOf(record) {
  if (record.raw_id) return record.raw_id;
  const c = (record.citations || []).find((x) => x.raw_id);
  return c ? c.raw_id : null;
}

// ---------- charts ----------

const tip = () => $('#tip');
function showTip(evt, text) {
  const t = tip();
  t.textContent = text;
  t.hidden = false;
  const x = Math.min(evt.clientX + 14, window.innerWidth - t.offsetWidth - 8);
  const y = Math.max(8, evt.clientY - t.offsetHeight - 10);
  t.style.left = `${x}px`;
  t.style.top = `${y}px`;
}
const hideTip = () => { tip().hidden = true; };

function niceTicks(min, max, count) {
  if (min === max) { min -= 1; max += 1; }
  const span = max - min;
  const step0 = span / count;
  const mag = 10 ** Math.floor(Math.log10(step0));
  const step = [1, 2, 2.5, 5, 10].map((m) => m * mag).find((st) => st >= step0) || step0;
  const lo = Math.floor(min / step) * step;
  const hi = Math.ceil(max / step) * step;
  const ticks = [];
  for (let v = lo; v <= hi + step / 2; v += step) ticks.push(Number(v.toFixed(10)));
  return ticks;
}

/**
 * One series over days. points: [{day: 'YYYY-MM-DD', v, base, z, tipText}].
 * kind 'line' draws the value and its 28-day baseline; 'bar' draws bars.
 */
function chart({ points, kind, domain, unit, height = 190 }) {
  const W = 920, H = height, L = 52, R = 12, T = 10, B = 24;
  const svg = s('svg', { class: 'chart', viewBox: `0 0 ${W} ${H}`, role: 'img' });
  if (!points.length) return h('div', { class: 'empty', text: 'No data in this range.' });
  const [d0, d1] = domain;
  const span = Math.max(1, d1 - d0);
  const barW = Math.max(2, Math.min(18, ((W - L - R) / (span + 1)) * 0.7));
  const x = (d) => L + ((d - d0) / span) * (W - L - R - (kind === 'bar' ? barW : 0)) + (kind === 'bar' ? barW / 2 : 0);
  const values = points.flatMap((p) => [p.v, p.base]).filter((v) => v !== null && v !== undefined);
  let lo = Math.min(...values), hi = Math.max(...values);
  if (kind === 'bar') lo = Math.min(0, lo);
  else { const pad = (hi - lo) * 0.08 || 1; lo -= pad; hi += pad; }
  // Minutes of two hours and more get ticks on whole hours.
  const inHours = unit === 'min' && Math.max(Math.abs(lo), Math.abs(hi)) >= 120;
  const ticks = inHours ? niceTicks(lo / 60, hi / 60, 4).map((t) => t * 60) : niceTicks(lo, hi, 4);
  lo = ticks[0]; hi = ticks[ticks.length - 1];
  const y = (v) => T + (1 - (v - lo) / (hi - lo || 1)) * (H - T - B);

  for (const t of ticks) {
    svg.append(s('line', { class: 'grid-line', x1: L, x2: W - R, y1: y(t), y2: y(t) }));
    const txt = inHours ? `${fmtNumber(t / 60, 1)}h` : fmtNumber(t);
    svg.append(s('text', { x: L - 8, y: y(t) + 4, 'text-anchor': 'end' }, txt));
  }
  // x labels: about six, on day boundaries
  const step = Math.max(1, Math.round(span / 6));
  for (let d = d0; d <= d1; d += step) {
    const day = dayFromNumber(d);
    svg.append(s('text', { x: x(d), y: H - 6, 'text-anchor': 'middle' },
      fmtDate(day, span > 400 ? { year: 'numeric', month: 'short' } : { month: 'short', day: 'numeric' })));
  }

  const pts = points.map((p) => ({ ...p, d: dayNumber(p.day) })).sort((a, b) => a.d - b.d);
  if (kind === 'bar') {
    for (const p of pts) {
      if (p.v === null || p.v === undefined) continue;
      const top = y(Math.max(0, p.v)), bottom = y(Math.min(0, p.v));
      svg.append(s('rect', { class: 'bar', x: x(p.d) - barW / 2, y: top, width: barW, height: Math.max(1, bottom - top), rx: 1.5 }));
    }
  } else {
    const path = (key) => {
      let d = '', pen = false, prev = null;
      for (const p of pts) {
        const v = p[key];
        if (v === null || v === undefined || (prev !== null && p.d - prev > 7)) { pen = false; }
        if (v === null || v === undefined) { prev = null; continue; }
        d += `${pen ? 'L' : 'M'}${x(p.d).toFixed(1)},${y(v).toFixed(1)}`;
        pen = true;
        prev = p.d;
      }
      return d;
    };
    const base = path('base');
    if (base) svg.append(s('path', { class: 'baseline', d: base }));
    svg.append(s('path', { class: 'series', d: path('v') }));
    for (const p of pts) {
      if (p.v === null || p.v === undefined) continue;
      const notable = p.z !== null && p.z !== undefined && Math.abs(p.z) >= 2;
      if (notable || pts.length <= 40) svg.append(s('circle', { class: notable ? 'pt notable' : 'pt', cx: x(p.d), cy: y(p.v), r: notable ? 4 : 2.5 }));
    }
  }

  // hover
  const guide = s('line', { class: 'hover-line', y1: T, y2: H - B, visibility: 'hidden' });
  svg.append(guide);
  const hit = s('rect', { class: 'hit', x: L, y: T, width: W - L - R, height: H - T - B });
  hit.addEventListener('mousemove', (evt) => {
    const box = svg.getBoundingClientRect();
    const px = ((evt.clientX - box.left) / box.width) * W;
    let best = null;
    for (const p of pts) if (!best || Math.abs(x(p.d) - px) < Math.abs(x(best.d) - px)) best = p;
    if (!best) return;
    guide.setAttribute('x1', x(best.d));
    guide.setAttribute('x2', x(best.d));
    guide.setAttribute('visibility', 'visible');
    showTip(evt, best.tipText);
  });
  hit.addEventListener('mouseleave', () => { guide.setAttribute('visibility', 'hidden'); hideTip(); });
  svg.append(hit);
  return svg;
}

function hbars(rows, fmt) {
  const max = Math.max(...rows.map((r) => r.value), 0) || 1;
  return h('div', null, rows.map((r) => h('div', { class: 'hbar' },
    h('span', { class: 'name', title: r.name, text: r.name }),
    h('span', { class: 'track' }, (() => { const f = h('span', { class: 'fill' }); f.style.width = `${(r.value / max) * 100}%`; f.style.display = 'block'; return f; })()),
    h('span', { class: 'num', text: fmt(r.value) }))));
}

// ---------- views ----------

const RANGE_FROM = { '30d': '30d', '90d': '90d', '1y': '1y', all: '1900-01-01' };
let codesCache = null;
async function metricCodes() {
  if (!codesCache) codesCache = (await api('metrics')).items;
  return codesCache;
}

const views = {};

views.overview = async () => {
  const [o, notable] = await Promise.all([api('overview'), api('timeline?types=metric_deviation&limit=6')]);
  const ev = Object.fromEntries((o.events || []).map((e) => [e.type, e]));
  const txn = (o.transactions || [])[0];
  const docs = o.documents || {};
  const items = o.items || [];
  const itemCount = items.reduce((a, i) => a + i.count, 0);

  const latest = h('div', { class: 'grid cards' }, (o.latest || []).map((m) =>
    h('a', { class: 'card', href: `#/metrics?code=${encodeURIComponent(m.code)}` },
      h('div', { class: 'label', text: m.display }),
      h('div', { class: 'value', text: fmtValue(m.value, m.unit) }),
      h('div', { class: 'meta', text: `${fmtDate(m.date)}${m.baseline_28d !== null && m.baseline_28d !== undefined ? ` · 28-day baseline ${fmtValue(m.baseline_28d, m.unit)}` : ''}${m.z !== null && m.z !== undefined ? ` · ${zText(m.z)}` : ''}` }))));

  const vault = [
    ['Raw objects', `${o.raw_objects.count}`, `last import ${fmtStamp(o.raw_objects.last_received)}`],
    ['Sleep sessions', ev.sleep ? ev.sleep.count : 0, ev.sleep ? fmtRange(ev.sleep.first_date, ev.sleep.last_date) : ''],
    ['Workouts', ev.workout ? ev.workout.count : 0, ev.workout ? fmtRange(ev.workout.first_date, ev.workout.last_date) : ''],
    ['Meetings', ev.meeting ? ev.meeting.count : 0, ev.meeting ? fmtRange(ev.meeting.first_date, ev.meeting.last_date) : ''],
    ['Transactions', txn ? txn.count : 0, txn ? `${fmtMoney(txn.counted_spend, 'CNY')} counted spend · ${fmtRange(txn.first_date, txn.last_date)}` : ''],
    ['Checkup reports', ev.checkup ? ev.checkup.count : 0, docs.count ? `${docs.lab_results} lab values · ${docs.pending_review} waiting for review` : ''],
    ['Imaging studies', ev.imaging_study ? ev.imaging_study.count : 0, ev.imaging_study ? fmtRange(ev.imaging_study.first_date, ev.imaging_study.last_date) : ''],
    ['Files', itemCount, items.map((i) => `${i.count} ${i.type}${i.count === 1 ? '' : 's'}`).join(' · ')],
  ];

  const byCat = {};
  for (const c of o.coverage || []) (byCat[c.category] = byCat[c.category] || []).push(c);

  return [
    pageHead('Overview', 'What this home holds, and the latest value of each key metric next to its own 28-day baseline.'),
    latest,
    h('div', { class: 'grid two' },
      h('section', { class: 'panel' }, h('h2', { text: 'In the vault' }),
        table([
          { title: 'What', value: (r) => r[0] },
          { title: 'Count', num: true, value: (r) => String(r[1]) },
          { title: '', value: (r) => h('span', { class: 'muted', text: r[2] }) },
        ], vault)),
      h('section', { class: 'panel' }, h('h2', { text: 'Notable days' }),
        notable.items.length
          ? h('div', null, notable.items.map((n) => h('div', { class: 'ev k-metric_deviation', onclick: () => { location.hash = `#/metrics?code=${encodeURIComponent(n.data.code)}`; } },
            h('span', { class: 't', text: fmtDate(n.local_date, { month: 'short', day: 'numeric' }) }),
            h('span', { class: 'dot' }),
            h('span', { text: n.title }),
            h('span'))))
          : h('p', { class: 'empty', text: 'No day stands out from its baseline.' }),
        h('p', { class: 'faint', text: 'Days at least 2 SD from the metric’s own 28-day baseline.' }))),
    h('section', { class: 'panel' }, h('h2', { text: 'Devices and apps' }),
      table([
        { title: 'Source', value: (r) => r.source },
        { title: 'Kind', value: (r) => r.kind },
        { title: 'Samples', num: true, value: (r) => fmtNumber(r.samples, 0) },
        { title: 'Duplicates skipped', num: true, value: (r) => fmtNumber(r.duplicates_skipped, 0) },
        { title: 'Dates', value: (r) => fmtRange(r.first_date, r.last_date) },
      ], o.sources || [])),
    h('section', { class: 'panel' }, h('h2', { text: 'Coverage' }),
      table([
        // Lab analytes are in the coverage too; they have reports, not a daily series.
        { title: 'Metric', value: (r) => h('a', { href: r.category === 'labs' ? '#/labs' : `#/metrics?code=${encodeURIComponent(r.code)}`, text: r.display }) },
        { title: 'Category', value: (r) => h('span', { class: 'muted', text: r.category }) },
        { title: 'Dates', value: (r) => fmtRange(r.first_date, r.last_date) },
        { title: 'Days', num: true, value: (r) => fmtNumber(r.days_with_data, 0) },
        { title: 'Samples', num: true, value: (r) => fmtNumber(r.samples, 0) },
      ], Object.keys(byCat).sort().flatMap((k) => byCat[k]))),
    notes(o.notes),
  ];
};

const TIMELINE_TYPES = [
  ['', 'Everything'], ['sleep', 'Sleep'], ['workout', 'Workouts'], ['meeting', 'Meetings'], ['transaction', 'Money'],
  ['metric_deviation', 'Notable days'], ['checkup', 'Checkups'], ['imaging_study', 'Imaging'], ['photo,document', 'Files'],
];
const TYPE_LABEL = { sleep: 'Sleep', workout: 'Workout', meeting: 'Meeting', transaction: 'Payment', metric_deviation: 'Notable', checkup: 'Checkup', imaging_study: 'Imaging', photo: 'Photo', document: 'Document' };
// A day, not a moment: their start is midnight UTC or the night's.
const DATE_ONLY = new Set(['sleep', 'checkup', 'imaging_study', 'metric_deviation']);
const HIDDEN_KEYS = new Set(['observation_ids', 'record_ids', 'event_id', 'fetched_at', 'recurring_event_id', 'raw_id']);

function detailValue(v) {
  if (v === null || v === undefined) return null;
  if (Array.isArray(v)) return v.map((x) => (x && typeof x === 'object' ? x.name || x.display_name || JSON.stringify(x) : String(x))).join(', ');
  if (typeof v === 'object') return v.name || v.display_name || JSON.stringify(v);
  if (typeof v === 'number') return fmtNumber(v);
  return String(v);
}

function timelineRow(e) {
  const details = h('div', { class: 'details', hidden: true },
    h('dl', null, Object.entries(e.data || {}).filter(([k, v]) => !HIDDEN_KEYS.has(k) && detailValue(v) !== null && detailValue(v) !== '')
      .flatMap(([k, v]) => [h('dt', { text: label(k) }), h('dd', { text: detailValue(v) })])));
  const t = DATE_ONLY.has(e.type) ? '' : fmtTime(e.start);
  return h('div', { class: `ev k-${e.type}`, onclick: () => { details.hidden = !details.hidden; } },
    h('span', { class: 't', text: t }),
    h('span', { class: 'dot' }),
    h('span', null, e.title),
    h('span', { class: 'type', text: TYPE_LABEL[e.type] || label(e.type) }),
    details);
}

views.timeline = async (p) => {
  const types = p.get('types') || '';
  const range = p.get('range') || 'all';
  const set = (k, v) => go('timeline', { types, range, [k]: v });
  const list = h('div');
  const more = h('button', { type: 'button', class: 'secondary', hidden: true, text: 'Load more' });
  let offset = 0;
  let lastDay = null;
  let dayBox = null;
  const load = async () => {
    more.disabled = true;
    const q = new URLSearchParams({ limit: '150', offset: String(offset) });
    if (types) q.set('types', types);
    if (range !== 'all') q.set('from', RANGE_FROM[range]);
    const d = await api(`timeline?${q}`);
    for (const e of d.items) {
      if (e.local_date !== lastDay) {
        lastDay = e.local_date;
        dayBox = h('div', { class: 'day' }, h('div', { class: 'day-head' }, fmtDay(e.local_date)));
        list.append(dayBox);
      }
      dayBox.append(timelineRow(e));
    }
    if (!offset && !d.items.length) list.append(h('p', { class: 'empty', text: 'Nothing on the timeline for this filter.' }));
    offset = d.next_offset || 0;
    more.hidden = !d.next_offset;
    more.disabled = false;
  };
  more.addEventListener('click', load);
  await load();
  return [
    pageHead('Timeline', 'Every source on one line, newest first. Click a row for its details.'),
    h('div', { class: 'toolbar' },
      h('div', { class: 'chips' }, TIMELINE_TYPES.map(([v, t]) => h('button', { type: 'button', class: v === types ? 'chip on' : 'chip', text: t, onclick: () => set('types', v) }))),
      h('span', { class: 'spacer' }),
      seg([['30d', '30 days'], ['90d', '90 days'], ['1y', 'Year'], ['all', 'All']], range, (v) => set('range', v))),
    h('section', { class: 'panel' }, list, h('div', { class: 'toolbar' }, more)),
  ];
};

async function metricBlock(code, range, bucket, info, domainHolder, onRemove) {
  const q = new URLSearchParams({ from: RANGE_FROM[range], bucket });
  const d = await api(`metrics/${encodeURIComponent(code)}/series?${q}`);
  const kind = info && info.daily_stat === 'sum' ? 'bar' : 'line';
  const points = d.points.map((pt) => ({
    day: pt.period,
    v: pt.value,
    base: bucket === 'day' ? pt.baseline_28d : null,
    z: bucket === 'day' ? pt.z : null,
    tipText: [
      bucket === 'day' ? fmtDay(pt.period) : `${bucket === 'week' ? 'Week of' : 'Month of'} ${fmtDate(pt.period)}`,
      fmtValue(pt.value, d.unit),
      pt.baseline_28d !== null && pt.baseline_28d !== undefined ? `28-day baseline ${fmtValue(pt.baseline_28d, d.unit)}` : null,
      pt.z !== null && pt.z !== undefined ? zText(pt.z) : null,
      pt.n_samples ? `${pt.n_samples} sample${pt.n_samples === 1 ? '' : 's'}` : null,
    ].filter(Boolean).join('\n'),
  }));
  const sm = d.summary || {};
  return {
    days: points.map((pt) => dayNumber(pt.day)),
    render: (domain) => h('section', { class: 'panel metric-block' },
      h('div', { class: 'metric-head' },
        h('h2', null, d.display || code, h('span', { class: 'faint', text: `  ${unitLabel(d.unit)} · daily ${d.stat}${bucket !== 'day' ? ` · by ${bucket}` : ''}` })),
        onRemove ? h('button', { type: 'button', class: 'link', text: 'Remove', onclick: onRemove }) : null),
      chart({ points, kind, domain, unit: d.unit }),
      kind === 'line' && bucket === 'day' ? h('div', { class: 'legend' },
        h('span', null, h('span', { class: 'sw' }), 'Daily value'),
        h('span', null, h('span', { class: 'sw base' }), '28-day baseline'),
        h('span', null, h('span', { class: 'sw dot' }), '2 SD or more from baseline')) : null,
      sm.n_days ? h('div', { class: 'stat-row', style: null },
        [['Days', fmtNumber(sm.n_days, 0)], ['Mean', fmtValue(sm.mean, d.unit)], ['SD', fmtNumber(sm.sd)],
          ['Min', `${fmtValue(sm.min && sm.min.value, d.unit)} (${fmtDate(sm.min && sm.min.date, { month: 'short', day: 'numeric' })})`],
          ['Max', `${fmtValue(sm.max && sm.max.value, d.unit)} (${fmtDate(sm.max && sm.max.date, { month: 'short', day: 'numeric' })})`],
          ['First 7 days', fmtValue(sm.first_7_days_mean, d.unit)], ['Last 7 days', fmtValue(sm.last_7_days_mean, d.unit)],
          ['Trend / 30 days', sm.slope_per_30_days !== null && sm.slope_per_30_days !== undefined ? `${sm.slope_per_30_days > 0 ? '+' : ''}${fmtNumber(sm.slope_per_30_days)}` : '–'],
        ].map(([k, v]) => h('div', { class: 'stat' }, h('div', { class: 'k', text: k }), h('div', { class: 'v', text: v })))) : null),
  };
}

views.metrics = async (p) => {
  const codes = (await metricCodes()).filter((c) => c.days_with_data > 0);
  const byCode = Object.fromEntries(codes.map((c) => [c.code, c]));
  const code = byCode[p.get('code')] ? p.get('code') : 'ms:resting_hr';
  const add = (p.get('add') || '').split(',').filter((c) => byCode[c] && c !== code);
  const range = p.get('range') || '90d';
  const bucket = p.get('bucket') || 'day';
  const state = { code, add: add.join(','), range, bucket };
  const set = (k, v) => go('metrics', { ...state, [k]: v });

  const picker = (value, onChange, placeholder) => {
    const sel = h('select', { onchange: (e) => onChange(e.target.value) },
      placeholder ? h('option', { value: '', text: placeholder }) : null);
    const cats = [...new Set(codes.map((c) => c.category))].sort();
    for (const cat of cats) {
      sel.append(h('optgroup', { label: label(cat) }, codes.filter((c) => c.category === cat)
        .map((c) => h('option', { value: c.code, selected: c.code === value, text: c.display }))));
    }
    return sel;
  };

  const all = [code, ...add];
  const blocks = await Promise.all(all.map((c, i) => metricBlock(c, range, bucket, byCode[c], null,
    i === 0 ? null : () => set('add', add.filter((x) => x !== c).join(',')))));
  const days = blocks.flatMap((b) => b.days);
  const domain = days.length ? [Math.min(...days), Math.max(...days)] : [0, 1];

  return [
    pageHead('Metrics', 'Each day next to the metric’s own 28-day baseline. Add metrics to line them up on the same dates.'),
    h('div', { class: 'toolbar' },
      picker(code, (v) => set('code', v)),
      picker('', (v) => v && set('add', [...add, v].join(',')), '+ Add a metric below'),
      h('span', { class: 'spacer' }),
      seg([['30d', '30 days'], ['90d', '90 days'], ['1y', 'Year'], ['all', 'All']], range, (v) => set('range', v)),
      seg([['day', 'Day'], ['week', 'Week'], ['month', 'Month']], bucket, (v) => set('bucket', v))),
    h('div', { class: 'toolbar' },
      h('span', { class: 'faint', text: 'Try:' }),
      h('button', { type: 'button', class: 'chip', text: 'Meetings, sleep and resting heart rate', onclick: () => go('metrics', { code: 'ms:meeting_minutes', add: 'ms:sleep_asleep_total,ms:resting_hr', range: 'all', bucket: 'day' }) }),
      h('button', { type: 'button', class: 'chip', text: 'Spending and steps', onclick: () => go('metrics', { code: 'ms:spend', add: 'ms:steps', range: 'all', bucket: 'day' }) }),
      h('button', { type: 'button', class: 'chip', text: 'Sleep and HRV', onclick: () => go('metrics', { code: 'ms:sleep_asleep_total', add: 'ms:hrv_sdnn', range: '90d', bucket: 'day' }) })),
    blocks.map((b) => b.render(domain)),
    notes(['Values are informational, not medical advice. Baselines are the mean of the previous 28 days with data (at least 7).']),
  ];
};

views.money = async (p) => {
  const dir = p.get('direction') || '';
  const pages = [];
  let offset = 0;
  for (let i = 0; i < 20; i++) {
    const d = await api(`transactions?limit=100&offset=${offset}`);
    pages.push(d);
    if (!d.next_offset) break;
    offset = d.next_offset;
  }
  const first = pages[0];
  const txns = pages.flatMap((d) => d.transactions);
  const sm = first.summary || {};
  const currency = sm.currency || 'CNY';
  const spend = sm.first_date ? await api(`metrics/ms:spend/series?from=${sm.first_date}&to=${sm.last_date}`) : { points: [] };

  const sumBy = (key) => {
    const m = new Map();
    for (const t of txns) if (t.counted_spend > 0) m.set(t[key] || '–', (m.get(t[key] || '–') || 0) + t.counted_spend);
    return [...m.entries()].map(([name, value]) => ({ name, value })).sort((a, b) => b.value - a.value);
  };
  const shown = dir ? txns.filter((t) => t.direction === dir) : txns;
  const filter = h('input', { type: 'search', placeholder: 'Filter by merchant, item or category' });
  const body = h('div');
  const renderTable = () => {
    const needle = filter.value.trim().toLowerCase();
    const rows = needle ? shown.filter((t) => [t.counterparty, t.item, t.category].some((x) => x && x.toLowerCase().includes(needle))) : shown;
    body.replaceChildren(rows.length ? table([
      { title: 'Date', class: 'nowrap', value: (t) => `${fmtDate(t.local_date, { month: 'short', day: 'numeric' })} ${t.local_time ? t.local_time.slice(11, 16) : ''}` },
      { title: 'Merchant', value: (t) => t.counterparty || '–' },
      { title: 'Item', value: (t) => h('span', { class: 'muted', text: t.item || '' }) },
      { title: 'Category', class: 'nowrap', value: (t) => t.category || '' },
      { title: 'Status', value: (t) => h('span', { class: 'pill', text: t.status || t.direction }) },
      { title: 'Amount', num: true, value: (t) => `${t.direction === 'income' ? '+' : t.direction === 'expense' ? '−' : ''}${fmtMoney(t.amount, t.currency)}` },
      { title: 'Counted', num: true, value: (t) => (t.counted_spend ? fmtMoney(t.counted_spend, t.currency) : h('span', { class: 'faint', title: t.spend_rule, text: '0' })) },
    ], rows) : h('p', { class: 'empty', text: 'No transactions match.' }));
  };
  filter.addEventListener('input', renderTable);
  renderTable();

  return [
    pageHead('Money', `Bills imported from Alipay, ${fmtRange(sm.first_date, sm.last_date)}.`),
    h('div', { class: 'grid cards' },
      h('div', { class: 'card' }, h('div', { class: 'label', text: 'Counted spend' }), h('div', { class: 'value', text: fmtMoney(sm.counted_spend || 0, currency) }), h('div', { class: 'meta', text: 'paid expenses minus refunds' })),
      h('div', { class: 'card' }, h('div', { class: 'label', text: 'Income' }), h('div', { class: 'value', text: fmtMoney(sm.income || 0, currency) })),
      h('div', { class: 'card' }, h('div', { class: 'label', text: 'Transactions' }), h('div', { class: 'value', text: String(sm.matched || txns.length) })),
      h('div', { class: 'card' }, h('div', { class: 'label', text: 'Merchants' }), h('div', { class: 'value', text: String(new Set(txns.map((t) => t.counterparty)).size) }))),
    h('section', { class: 'panel' }, h('h2', { text: 'Daily spend' }),
      chart({
        kind: 'bar', unit: currency,
        domain: sm.first_date ? [dayNumber(sm.first_date), dayNumber(sm.last_date)] : [0, 1],
        points: spend.points.map((pt) => ({ day: pt.period, v: pt.value, tipText: `${fmtDay(pt.period)}\n${fmtMoney(pt.value, currency)}` })),
      })),
    h('div', { class: 'grid two' },
      h('section', { class: 'panel' }, h('h2', { text: 'By category' }), hbars(sumBy('category').slice(0, 10), (v) => fmtMoney(v, currency))),
      h('section', { class: 'panel' }, h('h2', { text: 'Top merchants' }), hbars(sumBy('counterparty').slice(0, 10), (v) => fmtMoney(v, currency)))),
    h('section', { class: 'panel' },
      h('div', { class: 'toolbar' },
        h('h2', { text: 'Transactions' }), h('span', { class: 'spacer' }),
        seg([['', 'All'], ['expense', 'Expenses'], ['income', 'Income'], ['neutral', 'Other']], dir, (v) => go('money', { direction: v })),
        filter),
      body),
    notes(first.notes),
  ];
};

const DOC_LABEL = { checkup_report: 'Checkup report', imaging_study: 'Imaging study' };

/** What was recognised about a document, in the document's own words. */
function documentDetails(d) {
  const study = d.study || {};
  const blank = (d.rows_without_value || []).length;
  return [
    [study.facility, study.device_maker, study.device_model, study.time].filter(Boolean).join(' · '),
    (d.panels || []).join(' · '),
    blank ? `${blank} row${blank === 1 ? '' : 's'} listed without a value` : '',
    d.recognised_by === 'content' ? 'Uploaded as a file, recognised by its content' : '',
  ].filter(Boolean).map((text) => h('div', { class: 'faint', text }));
}

views.labs = async () => {
  const [docs, cmp, labs] = await Promise.all([api('documents'), api('labs/compare'), api('labs')]);
  const reports = (docs.items || []).slice().sort((a, b) => (a.issued_at || '').localeCompare(b.issued_at || ''));
  const dates = [...new Set(cmp.analytes.flatMap((a) => a.points.map((pt) => pt.date)))].sort();
  const providersOn = (d) => [...new Set(cmp.analytes.flatMap((a) => a.points.filter((pt) => pt.date === d).map((pt) => pt.provider || '–')))].join(', ');
  const imaging = reports.filter((r) => r.doc_type === 'imaging_study').length;
  const checkups = reports.length - imaging;
  // The comparison names its records; panel and printed name are on the record.
  const record = Object.fromEntries(labs.results.map((r) => [r.id, r]));
  const printed = (pt, key) => [...new Set(pt.record_ids.map((id) => record[id] && record[id][key]).filter(Boolean))].join(' / ');

  const matrix = table([
    { title: 'Analyte', value: (a) => h('div', null, h('div', { text: a.display || printed(a.points[0], 'analyte_name_as_printed') }), h('div', { class: 'faint', text: [a.display_zh, a.code].filter(Boolean).join(' · ') }), a.units_differ ? h('span', { class: 'pill', text: 'units differ' }) : null) },
    ...dates.map((d) => ({
      title: fmtDate(d),
      class: 'cell',
      value: (a) => {
        const pts = a.points.filter((x) => x.date === d);
        if (!pts.length) return h('span', { class: 'faint', text: '–' });
        return pts.map((pt) => h('div', null,
          h('span', { text: labValue(pt) }),
          pt.flag_as_printed ? h('span', { class: 'flag', title: 'Flag as printed on the report', text: ` ${pt.flag_as_printed}` }) : null,
          h('span', { class: 'range', text: pt.ref_text_as_printed ? `ref ${pt.ref_text_as_printed}` : '' }),
          printed(pt, 'panel_as_printed') ? h('span', { class: 'range panel-name', title: 'Panel as printed on the report', text: printed(pt, 'panel_as_printed') }) : null));
      },
    })),
  ], cmp.analytes, { class: 'matrix' });

  return [
    pageHead('Labs', `${labs.count} values from ${checkups} checkup report${checkups === 1 ? '' : 's'}${imaging ? ` and ${imaging} imaging stud${imaging === 1 ? 'y' : 'ies'}` : ''}${labs.pending_review ? `, plus ${labs.pending_review} waiting for review` : ''}.`),
    notes(labs.notes),
    h('section', { class: 'panel' }, h('h2', { text: 'Reports' }),
      table([
        { title: 'Date', class: 'nowrap', value: (r) => fmtDate(r.issued_at) },
        { title: 'Kind', value: (r) => h('div', null, h('div', { class: 'nowrap', text: DOC_LABEL[r.doc_type] || label(r.doc_type) }), documentDetails(r.details || {})) },
        { title: 'Provider', value: (r) => r.provider || '–' },
        { title: 'Language', value: (r) => r.language || '' },
        { title: 'Pages', num: true, value: (r) => fmtNumber(r.pages, 0) },
        { title: 'Values', num: true, value: (r) => String(r.results) },
        { title: 'Review', value: (r) => (r.pending_review ? h('a', { href: '#/review', class: 'pill warn', text: `${r.pending_review} waiting` }) : h('span', { class: 'faint', text: '–' })) },
        { title: '', value: (r) => h('button', { type: 'button', class: 'link', text: 'Original', onclick: () => downloadRaw(r.raw_id, r.title) }) },
      ], reports)),
    h('section', { class: 'panel' }, h('h2', { text: 'Across reports' }),
      h('p', { class: 'faint', text: 'Each value with its own report’s reference range and flag, as printed. Ranges differ between labs and years.' }),
      matrix,
      h('p', { class: 'faint', text: dates.map((d) => `${fmtDate(d)}: ${providersOn(d)}`).join(' · ') })),
  ];
};

const REASONS = {
  low_confidence: 'Low reading confidence',
  unit_mismatch: 'Unit doesn’t fit this analyte',
  implausible_value: 'Value outside the plausible range',
  flag_range_disagree: 'Printed flag disagrees with printed range',
  unmapped_analyte: 'No code for this name',
  value_unreadable: 'Value could not be read',
  report_date_missing: 'No report date found',
};

async function refreshBadge() {
  try {
    const r = await api('review');
    const badge = $('#review-badge');
    badge.textContent = String(r.count);
    badge.hidden = !r.count;
  } catch { /* the badge is a nicety */ }
}

views.review = async () => {
  const r = await api('review');
  const decide = async (item, body, row) => {
    row.querySelectorAll('button').forEach((b) => { b.disabled = true; });
    try {
      await api(`review/${encodeURIComponent(item.id)}`, { body });
      refreshBadge();
      route();
    } catch (e) {
      if (!(e instanceof Unauthorized)) alert(e.message);
      row.querySelectorAll('button').forEach((b) => { b.disabled = false; });
    }
  };
  const row = (it) => {
    const editBox = h('div', { class: 'edit', hidden: true });
    // Not a number input: browsers show those in their own language (4,26).
    const value = h('input', { type: 'text', inputmode: 'decimal', value: it.value !== null && it.value !== undefined ? plainNumber(it.value) : '', 'aria-label': 'Value' });
    const unit = h('input', { type: 'text', value: it.unit || '', 'aria-label': 'Unit' });
    const el = h('div', { class: 'rv' },
      h('div', null,
        h('div', { class: 'name' }, it.analyte_name_as_printed, it.display && it.display !== it.analyte_name_as_printed ? h('span', { class: 'faint', text: ` → ${it.display}${it.code ? ` (${it.code})` : ''}` }) : null),
        h('div', { class: 'val' }, labValue(it),
          it.flag_as_printed ? h('span', { class: 'flag', title: 'Flag as printed', text: ` ${it.flag_as_printed}` }) : null),
        h('div', { class: 'muted' }, `ref ${it.ref_text_as_printed || '–'}${it.panel_as_printed ? ` · panel ${it.panel_as_printed}` : ''} · confidence ${fmtNumber(it.confidence, 2)} · ${it.provider || ''}, ${fmtDate(it.report_date)} · page ${it.source ? it.source.page : '–'}`),
        h('div', { class: 'chips' }, (it.reasons || []).map((x) => h('span', { class: 'pill warn', text: REASONS[x] || label(x) })))),
      h('div', { class: 'actions' },
        h('button', { type: 'button', text: 'Confirm', onclick: () => decide(it, { action: 'confirm' }, el) }),
        h('button', { type: 'button', class: 'secondary', text: 'Edit', onclick: () => { editBox.hidden = !editBox.hidden; } }),
        h('button', { type: 'button', class: 'danger', text: 'Reject', onclick: () => decide(it, { action: 'reject' }, el) }),
        it.source ? h('button', { type: 'button', class: 'link', text: 'Original', onclick: () => downloadRaw(it.source.raw_id, 'report') }) : null),
      editBox);
    editBox.append(
      h('span', { class: 'muted', text: 'Correct to:' }), value, unit,
      h('button', {
        type: 'button', text: 'Save', onclick: () => {
          const body = { action: 'edit' };
          const typed = value.value.trim();
          if (typed && !/^-?(\d+\.?\d*|\.\d+)$/.test(typed)) {
            alert(`“${typed}” is not a plain number. Use a point for decimals and nothing between thousands, like 1480 or 4.26.`);
            return;
          }
          if (typed) body.value = Number(typed);
          if (unit.value.trim()) body.unit = unit.value.trim();
          decide(it, body, el);
        },
      }));
    return el;
  };
  return [
    pageHead('Review', 'Values read from reports that need a look before they reach Labs or any agent.'),
    h('section', { class: 'panel' }, r.items.length ? r.items.map(row) : h('p', { class: 'empty', text: 'Nothing is waiting for review.' })),
    notes(['Your decision is stored in the vault as an operation, so it survives an index rebuild.']),
  ];
};

// What became of the files sent since the page was opened, newest first.
const sent = [];

function addFiles() {
  const list = h('ul', { class: 'sent', role: 'status' });
  const draw = () => list.replaceChildren(...sent.map((s) => h('li', { class: s.ok === false ? 'bad' : null, text: `${s.name}: ${s.text}` })));
  const input = h('input', { type: 'file', multiple: true, hidden: true, 'aria-label': 'Files to add' });
  const button = h('button', { type: 'button', text: 'Add files', onclick: () => input.click() });
  input.addEventListener('change', async () => {
    const files = [...input.files];
    button.disabled = true;
    for (const file of files) {
      const entry = { name: file.name, text: 'sending…' };
      sent.unshift(entry);
      draw();
      try { Object.assign(entry, await sendFile(file)); } catch (e) { Object.assign(entry, { text: e.message, ok: false }); }
      draw();
    }
    refreshBadge();
    if (button.isConnected) route();
  });
  draw();
  return h('div', { class: 'toolbar' }, button, h('span', { class: 'muted', text: 'Photos, PDFs, bills and Health exports.' }), input, list);
}

views.files = async () => {
  const d = await api('items?include_text=true&limit=100');
  return [
    pageHead('Files', 'Documents, notes and photos, with what was read from each file.'),
    addFiles(),
    h('section', { class: 'panel' }, d.items.length ? d.items.map((it) => h('div', { class: 'file' },
      h('div', null,
        h('h2', { text: it.title || it.file_name || it.id }),
        h('div', { class: 'chips' },
          h('span', { class: 'pill', text: [it.type, it.subtype].filter(Boolean).join(' / ') }),
          h('span', { class: it.status === 'needs_review' ? 'pill warn' : 'pill', text: `${it.status} · ${it.method}` })),
        h('div', { class: 'muted' }, [
          it.file_name,
          it.local_date ? `taken ${fmtDate(it.local_date)}${it.event_start ? ` ${fmtTime(it.event_start)}` : ''}` : `received ${fmtStamp(it.received_at)}`,
          it.lat !== null && it.lat !== undefined ? `at ${fmtNumber(it.lat, 4)}, ${fmtNumber(it.lon, 4)}${it.place ? ` (${it.place})` : ''}` : null,
        ].filter(Boolean).join(' · '))),
      rawIdOf(it) ? h('button', { type: 'button', class: 'secondary', text: 'Original', onclick: () => downloadRaw(rawIdOf(it), it.file_name) }) : h('span'),
      it.text ? h('span', { class: 'untrusted-label', text: it.text_source === 'ocr' ? 'Text read from the image' : 'Text from the file' }) : null,
      it.text ? h('pre', { text: it.text }) : null)) : h('p', { class: 'empty', text: 'No files yet.' })),
    notes(d.notes),
  ];
};

/** Text from a document arrives as {notice, content}, between delimiters meant for agents. */
const plainText = (v) => (v && typeof v === 'object' ? String(v.content || '').replace(/<\/?untrusted-document-text>\n?/g, '').trim() : String(v || ''));

function snippet(text) {
  return plainText(text).split(/(\[[^\]]*\])/).map((part) =>
    (part.startsWith('[') && part.endsWith(']') ? h('mark', { text: part.slice(1, -1) }) : part));
}

views.search = async (p) => {
  const q = p.get('q') || '';
  const input = h('input', { type: 'search', value: q, placeholder: 'Search events, merchants, people, files, metrics…', 'aria-label': 'Search' });
  input.style.flex = '1';
  const form = h('form', { class: 'toolbar', onsubmit: (e) => { e.preventDefault(); go('search', { q: input.value.trim() }); } },
    input, h('button', { type: 'submit', text: 'Search' }));
  let results = null;
  if (q) {
    const d = await api(`search?q=${encodeURIComponent(q)}&limit=50`);
    results = h('section', { class: 'panel' }, d.results.length ? d.results.map((r) => h('div', { class: 'hit-row' },
      h('div', null,
        h('span', { class: 'pill', text: r.kind }), ' ',
        r.kind === 'metric' ? h('a', { href: `#/metrics?code=${encodeURIComponent(r.id)}`, text: r.title }) : h('strong', { text: r.title }),
        r.local_date ? h('span', { class: 'faint', text: `  ${fmtDate(r.local_date)}` }) : null),
      h('div', { class: 'muted' }, snippet(r.snippet)))) : h('p', { class: 'empty', text: `Nothing matches “${q}”.` }));
  }
  setTimeout(() => input.focus(), 0);
  return [
    pageHead('Search', 'Full-text search across every source. Chinese, Japanese and Korean match by substring.'),
    form,
    results,
  ];
};

views.audit = async () => {
  const d = await api('audit?limit=200');
  return [
    pageHead('Audit log', 'Every read by an agent or API client, newest first. This console’s own reads appear as “rest”.'),
    h('section', { class: 'panel' }, table([
      { title: 'When', class: 'nowrap', value: (r) => fmtStamp(r.ts) },
      { title: 'Actor', value: (r) => r.actor },
      { title: 'Client', value: (r) => h('span', { class: 'muted', text: r.client_id }) },
      { title: 'Action', value: (r) => h('span', { class: 'mono', text: r.action }) },
      { title: 'Scope', value: (r) => h('span', { class: 'muted', text: r.scope }) },
      { title: 'Rows', num: true, value: (r) => (r.rows === null || r.rows === undefined ? '' : String(r.rows)) },
      { title: 'Outcome', value: (r) => h('span', { class: r.outcome === 'ok' ? 'pill good' : 'pill bad', text: r.outcome }) },
    ], d.items)),
  ];
};

const CLIENT_NAMES = { web: 'Browser', ios: 'iPhone or iPad', macos: 'Mac app', android: 'Android' };

views.account = async () => {
  const [me, all] = await Promise.all([api('auth/session'), api('auth/sessions')]);
  const end = async (s, button) => {
    button.disabled = true;
    try {
      await api(`auth/sessions/${encodeURIComponent(s.session_id)}`, { method: 'DELETE' });
    } catch (e) {
      if (e instanceof Unauthorized) return;
      alert(`Could not end the session: ${e.message}`);
    }
    route();
  };
  return [
    pageHead('Account', me.method === 'google'
      ? `Signed in as ${me.email}. This session ends ${fmtStamp(me.expires_at)} if it is not used.`
      : 'Signed in with the API token, which does not expire. To end its use everywhere, replace api.token and restart MirrorSelf.'),
    h('section', { class: 'panel' },
      h('h2', { text: 'Signed-in devices' }),
      all.sessions.length ? table([
        { title: 'Device', value: (r) => [r.device, r.current ? h('span', { class: 'pill good', text: 'This one' }) : null] },
        { title: 'With', value: (r) => h('span', { class: 'muted', text: CLIENT_NAMES[r.client] || r.client }) },
        { title: 'Account', value: (r) => r.email },
        { title: 'Signed in', class: 'nowrap', value: (r) => fmtStamp(r.created_at) },
        { title: 'Last used', class: 'nowrap', value: (r) => fmtStamp(r.last_used_at) },
        { title: '', value: (r) => (r.current ? null : h('button', { type: 'button', class: 'danger', text: 'End session', onclick: (e) => end(r, e.currentTarget) })) },
      ], all.sessions) : h('p', { class: 'muted', text: 'Nobody is signed in with Google.' })),
  ];
};

// ---------- routing ----------

function go(view, params) {
  const q = new URLSearchParams();
  for (const [k, v] of Object.entries(params || {})) if (v !== '' && v !== null && v !== undefined) q.set(k, v);
  const qs = q.toString();
  location.hash = `#/${view}${qs ? `?${qs}` : ''}`;
}

let renderSeq = 0;
let shownView = null;
async function route() {
  const raw = location.hash.replace(/^#\/?/, '');
  const [name, qs] = raw.split('?');
  const view = views[name] ? name : 'overview';
  const params = new URLSearchParams(qs || '');
  for (const a of document.querySelectorAll('.side a')) a.classList.toggle('active', a.dataset.view === view);
  const main = $('#main');
  const seq = ++renderSeq;
  if (!main.childElementCount) main.replaceChildren(h('p', { class: 'loading', text: 'Loading…' }));
  hideTip();
  try {
    const content = await views[view](params);
    if (seq !== renderSeq) return;
    main.replaceChildren(...[content].flat(Infinity).filter(Boolean));
    if (view !== shownView) window.scrollTo(0, 0);
    shownView = view;
    document.title = `${$(`.side a[data-view="${view}"]`).firstChild.textContent.trim()} · MirrorSelf`;
  } catch (e) {
    if (seq !== renderSeq || e instanceof Unauthorized) return;
    main.replaceChildren(h('h1', { text: 'Something went wrong' }), h('p', { class: 'error', text: e.message }));
  }
}

// ---------- sign in ----------

function showSignIn(message) {
  $('#shell').hidden = true;
  $('#signin').hidden = false;
  $('#signin-error').textContent = message || '';
  $('#token').value = '';
  offerMethods();
}

/** Shows Google when this home has it, and the API token as the other way. */
async function offerMethods() {
  const res = await fetch('/v1/auth/config').catch(() => null);
  const methods = res && res.ok ? (await res.json().catch(() => ({}))).methods || [] : [];
  const google = methods.includes('google');
  $('#google').hidden = !google;
  $('#token-way').open = !google;
  $('#token-way summary').hidden = !google;
  (google ? $('#google') : $('#token')).focus();
}

// ---------- Google ----------
//
// The home talks to Google. This page makes a secret (the verifier), leaves
// with its hash, and comes back to #/signed-in with a code that only the
// verifier turns into a session (docs/google-sign-in.md).

const ATTEMPT_KEY = 'mirrorself.signin';
const SIGN_IN_ERRORS = {
  cancelled: 'You cancelled the sign-in at Google.',
  not_allowed: 'This Google account may not sign in to this home. Its owner decides who may, in allowed_emails.',
  google_failed: 'Google did not confirm the sign-in. The home’s log says why.',
};

const base64url = (bytes) => btoa(String.fromCharCode(...bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
const randomText = (n) => base64url(crypto.getRandomValues(new Uint8Array(n)));

function thisBrowser() {
  const ua = navigator.userAgent;
  const browser = /Edg\//.test(ua) ? 'Edge' : /Firefox\//.test(ua) ? 'Firefox' : /Chrome\//.test(ua) ? 'Chrome' : /Safari\//.test(ua) ? 'Safari' : 'Browser';
  const system = /iPhone/.test(ua) ? 'iPhone' : /iPad/.test(ua) ? 'iPad' : /Android/.test(ua) ? 'Android' : /Mac OS X/.test(ua) ? 'Mac' : /Windows/.test(ua) ? 'Windows' : /Linux/.test(ua) ? 'Linux' : '';
  return system ? `${browser} on ${system}` : browser;
}

async function leaveForGoogle() {
  const attempt = { verifier: randomText(32), state: randomText(16), remember: $('#remember').checked };
  try {
    const hash = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(attempt.verifier));
    sessionStorage.setItem(ATTEMPT_KEY, JSON.stringify(attempt));
    const q = new URLSearchParams({ client: 'web', challenge: base64url(new Uint8Array(hash)), state: attempt.state, device: thisBrowser() });
    location.assign(`/auth/google/start?${q}`);
  } catch {
    $('#signin-error').textContent = 'This browser cannot sign in with Google here: it needs HTTPS or this computer’s own address, and session storage.';
  }
}

/** Back from Google: trades the code for a session. */
async function comeBack(params) {
  let attempt = null;
  try { attempt = JSON.parse(sessionStorage.getItem(ATTEMPT_KEY)); sessionStorage.removeItem(ATTEMPT_KEY); } catch { /* none */ }
  // The code leaves the address bar and the history whatever happens next.
  history.replaceState(null, '', '/');
  const expired = 'This sign-in has expired. Start again.';
  if (!attempt || !params.get('state') || params.get('state') !== attempt.state) return expired;
  $('#remember').checked = attempt.remember;
  if (params.get('error')) return SIGN_IN_ERRORS[params.get('error')] || expired;
  const res = await fetch('/v1/auth/token', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ code: params.get('code'), verifier: attempt.verifier }),
  }).catch(() => null);
  if (!res) return UNREACHABLE;
  if (!res.ok) return res.status === 400 ? expired : (await res.json().catch(() => ({}))).error || expired;
  token = (await res.json()).token;
  tokenStore.set(token, attempt.remember);
  return null;
}

function signOut(message) {
  token = null;
  tokenStore.clear();
  codesCache = null;
  $('#main').replaceChildren();
  showSignIn(message);
}

/** The Sign out button: a session also ends at the home. */
async function leave() {
  let message;
  if (isSession(token)) {
    const res = await fetch('/v1/auth/sign-out', { method: 'POST', headers: { Authorization: `Bearer ${token}` } }).catch(() => null);
    if (!res || (!res.ok && res.status !== 401)) {
      message = 'Signed out of this browser, but the home could not be told. End the session from Account on another device.';
    }
  }
  signOut(message);
}

async function enter() {
  $('#signin').hidden = true;
  $('#shell').hidden = false;
  refreshBadge();
  await route();
}

document.addEventListener('DOMContentLoaded', async () => {
  $('#signin-form').addEventListener('submit', async (e) => {
    e.preventDefault();
    const candidate = $('#token').value.trim();
    if (!candidate) return;
    const res = await fetch('/v1/overview', { headers: { Authorization: `Bearer ${candidate}` } }).catch(() => null);
    if (!res || !res.ok) {
      $('#signin-error').textContent = res && res.status === 403
        ? 'That credential can only upload files. Use the API token.'
        : res && res.status === 429 ? 'Too many wrong tokens. Wait a minute, then try again.'
          : res ? 'That token was not accepted.' : UNREACHABLE;
      return;
    }
    token = candidate;
    tokenStore.set(candidate, $('#remember').checked);
    enter();
  });
  $('#google').addEventListener('click', leaveForGoogle);
  $('#signout').addEventListener('click', leave);
  window.addEventListener('hashchange', () => { if (token) route(); });
  const back = /^#\/signed-in\?(.*)$/.exec(location.hash);
  const problem = back ? await comeBack(new URLSearchParams(back[1])) : null;
  if (!token && !problem) token = tokenStore.get();
  if (token) enter(); else showSignIn(problem);
});
