'use strict';
// Seite fürs Handy. Texte aus Artikeln kommen nur als Text ins Dokument, nie als HTML.

const $ = id => document.getElementById(id);
const top_ = $('top'), main = $('main'), tabs = $('tabs'), toast = $('toast');

const TABS = [['overview', 'Überblick'], ['all', 'Alle'], ['starred', 'Gemerkt'], ['feeds', 'Blogs'], ['search', 'Suche']];
const PERIODS = [['today', 'Heute'], ['yesterday', 'Gestern'], ['3days', '3 Tage'], ['week', 'Woche']];

/** Geladene Listen mit Scrollstand, damit „Zurück“ dort landet, wo man war. */
const lists = new Map();
const blogs = new Map();  // Name je Blog
let shown = '';     // Adresse der gerade gezeigten Ansicht
let run = 0;        // Zähler gegen verspätete Antworten
let lastList = '#overview';

const setting = (name, standard) => localStorage.getItem(name) ?? standard;
const unreadOnly = () => setting('unread', '1') === '1';

function el(tag, props = {}, ...children) {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(props)) {
    if (value == null || value === false) continue;
    if (name.startsWith('on')) node.addEventListener(name.slice(2), value);
    else if (name === 'class') node.className = value;
    else node.setAttribute(name, value === true ? '' : value);
  }
  node.append(...children.filter(c => c != null && c !== false));
  return node;
}

let toastTimer;
function say(text, undo) {
  const hide = () => { toast.hidden = true; };
  toast.replaceChildren(text, ...(undo ? [el('button', { onclick: () => { hide(); undo(); } }, 'Rückgängig')] : []));
  toast.hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(hide, undo ? 6000 : 3500);
}

class LoggedOut extends Error {}

async function api(path, body) {
  const options = { headers: { 'X-Reader': '1' }, credentials: 'same-origin' };
  if (body !== undefined) {
    options.method = 'POST';
    options.body = JSON.stringify(body);
  }
  let res;
  try {
    res = await fetch(path, options);
  } catch {
    throw new Error('Homeserver nicht erreichbar');
  }
  const data = await res.json().catch(() => ({}));
  if (res.status === 401) throw new LoggedOut('Nicht angemeldet');
  if (!res.ok) throw new Error(data.error || `Fehler ${res.status}`);
  return data;
}

function when(seconds) {
  const date = new Date(seconds * 1000), now = new Date();
  return date.toDateString() === now.toDateString()
    ? date.toLocaleTimeString('de-DE', { hour: '2-digit', minute: '2-digit' })
    : date.toLocaleDateString('de-DE', { day: '2-digit', month: '2-digit' });
}

/** Nur echte Webadressen werden zu Links. */
const web = url => /^https?:\/\//i.test(url || '') ? url : null;
const link = (url, ...children) => el('a', { href: url, target: '_blank', rel: 'noopener noreferrer' }, ...children);

/** Überträgt einen neuen Stand in alle geladenen Listen. */
function remember(id, change) {
  for (const { data } of lists.values()) {
    for (const item of data.items || []) {
      for (const s of [item, ...(item.members || [])]) if (s.id === id) Object.assign(s, change);
    }
  }
}

async function act(story, action) {
  await actAll([story], action);
}

async function actAll(stories, action) {
  const [name, value] = { read: ['read', true], unread: ['read', false], star: ['starred', true], unstar: ['starred', false] }[action];
  await api('/web/actions', stories.map(s => ({ id: s.id, action })));
  for (const s of stories) {
    s[name] = value;
    remember(s.id, { [name]: value });
  }
  if (name === 'read') lists.delete('#feeds'); // Zahlen stimmen nicht mehr
}

// ---------- Listen ----------

const SWIPE = 80;   // so weit muss der Finger, damit es zählt
const EDGE = 24;    // am Rand gehört das Wischen dem Handy („Zurück“)
/** Was zuletzt zusammen als gelesen markiert wurde, damit Zurückwischen genau das rückgängig macht. */
const swiped = new WeakMap();

/** Ein zugeklapptes Thema zählt als Ganzes, sonst nur der Artikel selbst. */
function readTargets(s, more) {
  const all = more?.getAttribute('aria-expanded') === 'false' ? [s, ...s.members] : [s];
  const open = all.filter(x => !x.read);
  return open.length
    ? { action: 'read', stories: open, label: all.length > 1 ? 'Thema gelesen' : 'Gelesen' }
    : { action: 'unread', stories: swiped.get(s) || [s], label: 'Ungelesen' };
}

/** Nach rechts wischen: gelesen, nach links: merken. */
function swipe(node, slide, s, more) {
  let start = null, dx = 0, moving = false, busy = false;
  const label = el('span', { class: 'under', 'aria-hidden': 'true' });
  node.prepend(label);
  const plan = () => dx > 0 ? readTargets(s, more)
    : { action: s.starred ? 'unstar' : 'star', stories: [s], label: s.starred ? 'Nicht merken' : 'Merken' };
  const reset = () => {
    start = null; dx = 0; moving = false;
    node.classList.remove('moving');
    slide.style.transform = '';
  };
  slide.addEventListener('pointerdown', e => {
    if (busy || !e.isPrimary || e.pointerType === 'mouse' || e.clientX < EDGE || e.clientX > innerWidth - EDGE) return;
    start = { x: e.clientX, y: e.clientY };
  });
  slide.addEventListener('pointermove', e => {
    if (!start || !e.isPrimary) return;
    dx = e.clientX - start.x;
    if (!moving) {
      if (Math.abs(e.clientY - start.y) > 10) return reset(); // blättern
      if (Math.abs(dx) < 12) return;
      moving = true;
      slide.setPointerCapture(e.pointerId);
      node.classList.add('moving');
    }
    label.textContent = plan().label;
    label.className = `under ${dx > 0 ? 'right' : 'left'}${Math.abs(dx) >= SWIPE ? ' ready' : ''}`;
    slide.style.transform = `translateX(${Math.max(-160, Math.min(160, dx))}px)`;
  });
  slide.addEventListener('pointercancel', reset);
  slide.addEventListener('pointerup', async () => {
    if (!moving) return reset();
    const todo = Math.abs(dx) >= SWIPE ? plan() : null;
    // Der Klick, der auf das Loslassen folgt, soll den Artikel nicht öffnen.
    const swallow = e => { e.stopPropagation(); e.preventDefault(); };
    node.addEventListener('click', swallow, { capture: true });
    setTimeout(() => node.removeEventListener('click', swallow, { capture: true }), 50);
    reset();
    if (!todo) return;
    busy = true;
    try {
      await actAll(todo.stories, todo.action);
      if (todo.action === 'read') swiped.set(s, todo.stories); else if (todo.action === 'unread') swiped.delete(s);
      const list = lists.get(shown);
      if (list?.unread) {
        redraw(list);
        if (todo.action === 'read') {
          say(todo.label, async () => {
            try {
              await actAll(todo.stories, 'unread');
              if (lists.get(shown) === list) redraw(list);
            } catch (e) { failed(e); }
          });
        }
        return;
      }
      // Themen neu zeichnen, damit auch die Berichte darunter den neuen Stand zeigen.
      node.replaceWith(row(s, more));
      const members = more?.closest('.row')?.nextElementSibling;
      if (members?.classList.contains('members')) members.replaceChildren(...s.members.map(m => row(m)));
    } catch (e) { failed(e); }
    busy = false;
  });
}

function row(s, more) {
  const open = el('button', { class: 'open', onclick: () => { location.hash = 'story/' + encodeURIComponent(s.id); } },
    el('span', { class: 'meta' }, !s.read && el('span', { class: 'dot', role: 'img', 'aria-label': 'ungelesen' }),
      s.blog, ' · ', when(s.published), s.starred && ' · ★'),
    el('span', { class: 'title' }, s.title),
    s.topic && el('span', { class: 'topic' }, s.topic),
    s.teaser && el('span', { class: 'teaser' }, s.teaser),
    s.blogs?.length > 1 && el('span', { class: 'blogs' }, `${s.blogs.length} Blogs: ${s.blogs.join(', ')}`));
  const slide = el('div', { class: 'slide' }, open, more);
  const node = el('div', { class: `row${s.read ? ' read' : ''}${s.gold ? ' gold' : ''}` }, slide);
  swipe(node, slide, s, more);
  return node;
}

function entry(s, expanded) {
  if (!s.members?.length) return [row(s)];
  const members = el('div', { class: 'members' }, ...s.members.map(m => row(m)));
  members.hidden = !expanded.has(s.id);
  const label = () => { more.textContent = members.hidden ? `+${s.members.length}` : '–'; };
  const more = el('button', {
    class: 'more', 'aria-label': 'Weitere Berichte', 'aria-expanded': String(!members.hidden),
    onclick: () => {
      members.hidden = !members.hidden;
      members.hidden ? expanded.delete(s.id) : expanded.add(s.id);
      more.setAttribute('aria-expanded', String(!members.hidden));
      label();
    },
  });
  label();
  return [row(s, more), members];
}

/** Bei „Ungelesen“ steht ein ungelesener Bericht für das Thema, der gelesene rutscht darunter. */
function unreadFirst(s, expanded) {
  const next = s.read && s.members?.find(m => !m.read);
  if (!next) return s;
  Object.assign(next, { topic: s.topic, blogs: s.blogs, members: [s, ...s.members.filter(m => m !== next)] });
  for (const name of ['topic', 'blogs', 'members']) delete s[name];
  if (expanded.delete(s.id)) expanded.add(next.id);
  return next;
}

function showItems(list, empty) {
  list.empty = empty;
  const { data, expanded } = list;
  if (list.unread) data.items = data.items.map(s => unreadFirst(s, expanded));
  // Ganz Gelesenes bleibt in den Daten, damit „Rückgängig“ es an derselben Stelle zeigt.
  const items = list.unread ? data.items.filter(s => !s.read) : data.items;
  main.replaceChildren(...(items.length
    ? items.flatMap(s => entry(s, expanded))
    : [el('p', { class: 'note' }, empty)]));
  if (list.instead && items.length) main.prepend(el('p', { class: 'hint' }, 'Heute gibt es noch keine Themen, deshalb ein längerer Zeitraum.'));
}

function redraw(list) {
  const y = scrollY;
  showItems(list, list.empty);
  scrollTo(0, y);
}

function chip(text, on, onclick) {
  return el('button', { class: on ? 'chip on' : 'chip', 'aria-pressed': String(on), onclick }, text);
}

function heading(title, { filter = true, back = false } = {}) {
  return el('div', { class: 'bar' },
    back && el('button', { class: 'chip', 'aria-label': 'Zurück', onclick: () => { location.hash = back; } }, '‹'),
    el('h1', {}, title),
    filter && chip('Ungelesen', unreadOnly(), () => {
      localStorage.setItem('unread', unreadOnly() ? '0' : '1');
      reload();
    }),
    el('button', { class: 'chip', 'aria-label': 'Neu laden', onclick: reload }, '↻'));
}

function reload() {
  lists.clear();
  shown = '';
  route();
}

/** Lädt eine Liste oder nimmt die schon geladene. `null` = inzwischen ist eine andere Ansicht dran. */
async function load(key, path) {
  const mine = run;
  if (!lists.has(key)) {
    main.replaceChildren(el('p', { class: 'note' }, 'Wird geladen …'));
    const data = await api(path);
    if (mine !== run) return null;
    lists.set(key, { data, unread: path.endsWith('&unread=1') && !/[?&]view=(starred|search)&/.test(path), expanded: new Set(), scroll: 0 });
  }
  return lists.get(key);
}

async function showList(key, path, empty) {
  const list = await load(key, path);
  if (!list) return;
  showItems(list, empty);
  scrollTo(0, list.scroll);
}

const query = args => '/web/list?' + new URLSearchParams({ ...args, unread: unreadOnly() ? '1' : '0' });
const nothing = () => unreadOnly() ? 'Nichts Ungelesenes.' : 'Keine Artikel.';

const views = {
  async overview(key) {
    const wanted = setting('period', 'today');
    const paint = period => top_.replaceChildren(heading('Überblick'), el('div', { class: 'chips' }, ...PERIODS.map(([id, name]) =>
      chip(name, id === period, () => { localStorage.setItem('period', id); reload(); }))));
    paint(wanted);
    let list = await load(key, query({ view: 'overview', period: wanted }));
    // Morgens gibt es für „Heute“ oft noch kein Thema, dann den nächstlängeren Zeitraum zeigen.
    for (const period of wanted === 'today' ? ['3days', 'week'] : []) {
      if (!list || list.data.items.length) break;
      lists.delete(key);
      list = await load(key, query({ view: 'overview', period }));
      if (list) list.instead = period;
    }
    if (!list) return;
    paint(list.instead || wanted);
    showItems(list, 'Kein Thema, über das mehrere Blogs berichten. Einzelne Artikel stehen unter „Alle“.');
    scrollTo(0, list.scroll);
  },
  all(key) {
    top_.replaceChildren(heading('Alle Artikel'));
    return showList(key, query({ view: 'all' }), nothing());
  },
  starred(key) {
    top_.replaceChildren(heading('Gemerkt', { filter: false }));
    return showList(key, query({ view: 'starred' }), 'Noch nichts gemerkt.');
  },
  async feeds(key) {
    top_.replaceChildren(heading('Blogs', { filter: false }));
    const list = await load(key, '/web/nav');
    if (!list) return;
    for (const f of list.data.feeds) blogs.set(f.id, f.title);
    // Blogs mit Ungelesenem zuerst, sonst bleibt die Reihenfolge.
    const feeds = [...list.data.feeds].sort((a, b) => (b.unread > 0) - (a.unread > 0));
    main.replaceChildren(...feeds.map(f => el('button', {
      class: 'feed', onclick: () => { location.hash = 'feed/' + encodeURIComponent(f.id); },
    }, f.icon ? el('img', { src: 'data:image/png;base64,' + f.icon, alt: '' }) : el('i'),
      el('span', {}, f.title), f.unread > 0 && el('b', {}, String(f.unread)))),
    el('p', { class: 'note' }, el('button', { class: 'chip', onclick: logout }, 'Abmelden')));
    scrollTo(0, list.scroll);
  },
  async feed(key, id) {
    top_.replaceChildren(heading(blogs.get(id) || 'Blog', { back: 'feeds' }));
    const list = await load(key, query({ view: 'feed', feed: id }));
    if (!list) return;
    const preload = chip('Vorab laden', list.data.preload, async () => {
      preload.disabled = true;
      try {
        const on = (await api('/web/preload', { feed: id, on: !list.data.preload })).preload;
        list.data.preload = on;
        preload.className = on ? 'chip on' : 'chip';
        preload.setAttribute('aria-pressed', String(on));
        say(on ? 'Neue Artikel lädt der Server vorab komplett.' : 'Artikel lädt der Server erst beim Öffnen komplett.');
      } catch (e) { failed(e); }
      preload.disabled = false;
    });
    top_.append(el('div', { class: 'chips' }, preload));
    showItems(list, nothing());
    scrollTo(0, list.scroll);
  },
  async search(key, words) {
    const input = el('input', { type: 'search', placeholder: 'Artikel durchsuchen …', 'aria-label': 'Suche', enterkeyhint: 'search', value: words });
    top_.replaceChildren(el('form', {
      class: 'bar', onsubmit: e => {
        e.preventDefault();
        input.blur();
        location.hash = 'search/' + encodeURIComponent(input.value.trim());
      },
    }, input));
    if (words) return showList(key, query({ view: 'search', q: words }), 'Keine Treffer.');
    main.replaceChildren(el('p', { class: 'note' }, 'Durchsucht Titel und Text aller gespeicherten Artikel.'));
    input.focus();
  },
  story: showStory,
};

// ---------- Artikel ----------

function span(s) {
  let node = document.createTextNode(s.text);
  if (s.code) node = el('code', {}, node);
  if (s.bold) node = el('strong', {}, node);
  if (s.italic) node = el('em', {}, node);
  return web(s.link) ? link(s.link, node) : node;
}

function content(kind) {
  if (kind === 'Rule') return el('hr');
  const [[name, value]] = Object.entries(kind);
  switch (name) {
    case 'Paragraph': return el('p', {}, ...value.map(span));
    case 'Heading': return el('h2', {}, ...value[1].map(span));
    case 'Caption': return el('p', { class: 'caption' }, ...value.map(span));
    case 'Code': return el('pre', {}, value);
    case 'Image': {
      if (!web(value.url)) return null;
      const image = el('img', { src: value.url, alt: value.alt, loading: 'lazy' });
      image.addEventListener('error', () => image.remove());
      return web(value.link) ? link(value.link, image) : image;
    }
    default: return null;
  }
}

function block(b) {
  let node = content(b.kind);
  if (!node) return null;
  if (b.marker) node = el('div', { class: 'item' }, el('span', { class: 'marker' }, b.marker), node);
  const classes = [b.indent && `in${Math.min(b.indent, 3)}`, b.quote && 'quote'].filter(Boolean);
  return classes.length ? el('div', { class: classes.join(' ') }, node) : node;
}

async function showStory(key, id) {
  const mine = run;
  const back = el('button', { class: 'chip', onclick: () => { location.hash = lastList; } }, '‹ Zurück');
  top_.replaceChildren(el('div', { class: 'bar' }, back));
  main.replaceChildren(el('p', { class: 'note' }, 'Wird geladen …'));
  const s = await api('/web/story?id=' + encodeURIComponent(id));
  if (mine !== run) return;

  const toggle = (on, yes, no, does, undoes) => {
    const button = el('button', {
      onclick: async () => {
        button.disabled = true;
        try { await act(s, on() ? undoes : does); } catch (e) { failed(e); }
        button.disabled = false;
        paint();
      },
    });
    const paint = () => {
      button.className = on() ? 'chip on' : 'chip';
      button.textContent = on() ? yes : no;
    };
    paint();
    return { button, paint };
  };
  const star = toggle(() => s.starred, '★ Gemerkt', '☆ Merken', 'star', 'unstar');
  const unread = toggle(() => !s.read, 'Ungelesen', 'Gelesen', 'unread', 'read');
  top_.replaceChildren(el('div', { class: 'bar' }, back, el('span', { class: 'space' }), unread.button, star.button));

  const share = web(s.url) && navigator.share && el('button', {
    class: 'chip', onclick: () => navigator.share({ title: s.title, url: s.url }).catch(() => {}),
  }, 'Teilen');
  const hint = el('p', { class: 'partial', role: 'status' }, 'Kompletter Artikel wird geladen …');
  const body = el('div', {}, ...s.blocks.map(block).filter(Boolean));
  hint.hidden = s.full;
  const source = web(s.url) && link(s.url, 'Im Browser öffnen');
  if (source) source.className = 'chip main';
  main.replaceChildren(el('article', {},
    el('div', { class: 'meta' }, s.blog),
    el('h1', {}, s.title),
    el('div', { class: 'meta' }, [new Date(s.published * 1000).toLocaleString('de-DE', { dateStyle: 'medium', timeStyle: 'short' }), s.author].filter(Boolean).join(' · ')),
    hint, body,
    el('div', { class: 'chips' }, source, share),
    s.similar.length > 0 && el('h2', {}, 'Ähnliche Artikel'),
    ...s.similar.map(o => el('p', {}, el('a', { href: '#story/' + encodeURIComponent(o.id) }, o.title)))));
  scrollTo(0, 0);
  if (!s.full) loadFull(id, hint, body, mine);

  if (!s.read) {
    try { await act(s, 'read'); } catch (e) { failed(e); }
    if (mine === run) unread.paint();
  }
}

/** Ersetzt den Anriss durch den kompletten Artikel, sobald der Server ihn geladen hat. */
async function loadFull(id, hint, body, mine) {
  let note;
  try {
    const full = await api('/web/full?id=' + encodeURIComponent(id));
    if (mine !== run) return;
    if (full.blocks?.length) body.replaceChildren(...full.blocks.map(block).filter(Boolean));
    note = full.note;
  } catch (error) {
    if (mine !== run) return;
    if (error instanceof LoggedOut) return showLogin();
    note = error.message;
  }
  hint.textContent = note || '';
  hint.hidden = !note;
}

// ---------- Anmeldung und Ablauf ----------

function showLogin() {
  run++;
  shown = '';
  lists.clear();
  tabs.hidden = true;
  top_.replaceChildren();
  const code = el('input', { name: 'code', autocomplete: 'one-time-code', autocapitalize: 'off', autocorrect: 'off', spellcheck: 'false', 'aria-label': 'Code', placeholder: 'Code' });
  main.replaceChildren(el('form', {
    class: 'login', onsubmit: async e => {
      e.preventDefault();
      try {
        await api('/web/login', { code: code.value });
        route();
      } catch (err) {
        code.value = '';
        say(err.message);
      }
    },
  }, el('img', { src: '/icon.png', alt: '' }), el('h1', {}, 'RSS-Reader'),
    el('p', {}, 'Den Code zeigt „reader pair“ auf dem Homeserver. Er gilt 10 Minuten.'),
    code, el('button', { class: 'chip main' }, 'Anmelden')));
  code.focus();
}

async function logout() {
  try {
    await api('/web/logout', {});
    showLogin();
  } catch (e) { failed(e); }
}

function failed(error) {
  if (error instanceof LoggedOut) showLogin();
  else say(error.message);
}

async function route() {
  const old = lists.get(shown);
  if (old) old.scroll = scrollY;
  run++;
  const mine = run;
  const hash = location.hash || '#overview';
  const [name, ...rest] = hash.slice(1).split('/');
  const view = Object.hasOwn(views, name) ? name : 'overview';
  shown = view === 'story' ? '' : hash;
  if (view !== 'story') lastList = hash;

  const tab = view === 'feed' ? 'feeds' : view;
  tabs.hidden = view === 'story';
  tabs.replaceChildren(...TABS.map(([id, label]) => el('button', {
    class: id === tab && 'on', 'aria-current': id === tab && 'page',
    // Ein Tipp auf den Reiter lädt frisch, nur „Zurück“ zeigt den alten Stand.
    onclick: () => {
      lists.delete('#' + id);
      if (location.hash === '#' + id) reload(); else location.hash = id;
    },
  }, label)));

  let arg = '';
  try { arg = decodeURIComponent(rest.join('/')); } catch { /* kaputte Adresse */ }
  try {
    await views[view](hash, arg);
  } catch (error) {
    if (mine !== run) return;
    if (!(error instanceof LoggedOut)) main.replaceChildren(el('p', { class: 'note' }, error.message));
    failed(error);
  }
}

history.scrollRestoration = 'manual';
addEventListener('hashchange', route);
route();
