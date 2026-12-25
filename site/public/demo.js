// A small working copy of the app's window. Nothing here waits: a key changes the state, and the
// window is drawn again at once, as in the app.
import { icon } from './icons.js';
import { messages } from './mail.js';

const splits = [['Primary', 'inbox'], ['Updates', 'bell'], ['Promotions', 'horn'], ['Social', 'people']];
const boxes = [['starred', 'Starred', 'star', 'S'], ['sent', 'Sent', 'send', 'T'], ['drafts', 'Drafts', 'draft', 'D'], ['all', 'All Mail', 'archive', 'A'], ['labels', 'Labels', 'tag', 'L'], ['spam', 'Spam', 'spam', '!'], ['trash', 'Trash', 'trash', '#']];

const el = (tag, className, ...children) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  node.append(...children.filter(child => child != null && child !== false));
  return node;
};
const button = (className, label, run, ...children) => {
  const node = el('button', className, ...children);
  node.type = 'button';
  // The keys do all of it, so that Tab does not have to go through every button.
  node.tabIndex = -1;
  if (label) node.title = node.ariaLabel = label;
  node.addEventListener('click', run);
  return node;
};
const initials = name => name.split(' ').map(word => word[0]).join('').slice(0, 2);
const lights = () => el('span', 'd-lights', el('i'), el('i'), el('i'));

export function startDemo(root, says) {
  let place = 0, at = 0, open = false, words = null, side = true, going = false, last = null, touched = false, slipTimer = 0;
  const wide = () => root.clientWidth >= 900;
  const elsewhere = () => typeof place === 'string';

  const isHere = message => {
    if (words) return `${message.from} ${message.subject} ${message.snippet}`.toLowerCase().includes(words.toLowerCase());
    if (!elsewhere()) return message.place === 'inbox' && message.split === place;
    if (place === 'starred') return message.starred && !['trash', 'spam'].includes(message.place);
    if (place === 'all') return !['trash', 'spam', 'drafts'].includes(message.place);
    return message.place === place;
  };
  const list = () => messages.filter(isHere);
  const current = () => list()[at];
  const unread = split => messages.filter(message => message.place === 'inbox' && message.split === split && message.unread).length;
  const title = () => words != null ? 'Search' : elsewhere() ? boxes.find(box => box[0] === place)[1] : splits[place][0];

  const aside = el('aside', 'd-side'), rows = el('div', 'd-rows'), tabs = el('div', 'd-tabs'), reader = el('div', 'd-reader');
  const name = el('div', 'd-name'), slip = el('div', 'd-slip');
  rows.setAttribute('role', 'listbox');
  rows.ariaLabel = 'Mail';
  slip.setAttribute('role', 'status');

  const field = document.createElement('input');
  field.type = 'text';
  field.placeholder = 'Search';
  field.ariaLabel = 'Search the sample mail';
  field.tabIndex = -1;
  field.addEventListener('focus', () => { touch(); if (words == null) { words = ''; at = 0; render(); } });
  field.addEventListener('input', () => { words = field.value; at = 0; render(); });
  const search = el('label', 'd-search', icon('search'), field);

  const tool = (label, picture, run) => button('d-tool', label, run, icon(picture));
  const writing = () => say('Writing is only in the real app');
  const labels = () => say('Labels are only in the real app');
  const more = () => say('This menu is only in the real app');
  const starTool = tool('Star (S)', 'star', () => act('star'));
  const change = () => el('span', 'd-glass d-needs', tool('Archive (E)', 'archive', () => act('archive')), tool('Move to the trash (Delete)', 'trash', () => act('trash')), tool('Spam (!)', 'spam', () => act('spam')));
  const toolbar = el('div', 'd-toolbar',
    el('span', 'd-lead', lights(), el('span', 'd-glass', tool('Back (Esc)', 'back', close))),
    el('span', 'd-glass d-wide', tool('New mail (C)', 'compose', writing)),
    el('span', 'd-glass d-wide d-needs', tool('Reply (R)', 'reply', writing), tool('Reply to all (A)', 'replyAll', writing), tool('Forward (F)', 'forward', writing)),
    change(),
    el('span', 'd-glass d-needs', tool('Label (L)', 'tag', labels), starTool),
    search);
  const sideTool = () => el('span', 'd-glass', tool('Sidebar', 'sidebar', () => { side = !side; render(); }));
  const finder = el('span', 'd-glass d-finder', tool('Search (/)', 'search', find));
  const head = el('header', 'd-head', el('span', 'd-lead', lights(), sideTool()), name, el('span', 'd-glass', tool('More', 'more', more)), finder);
  const read = el('section', 'd-read', toolbar, reader);
  root.append(aside, el('section', 'd-list', head, tabs, rows), read, slip);

  const placeRow = (to, text, picture, hint) => button(`d-place${words == null && place === to ? ' on' : ''}`, '', () => go(to), icon(picture), el('span', '', text), hint ? el('small', '', hint) : null);

  const row = (message, ix) => {
    const people = message.earlier ? [`${message.from.split(' ')[0]}, ${message.earlier.at(-1)[0] === 'You' ? 'you' : message.earlier.at(-1)[0].split(' ')[0]}`, el('small', '', String(message.earlier.length + 1))] : [message.from];
    const node = el('div', `d-row${ix === at ? ' on' : ''}${message.unread ? ' new' : ''}`,
      el('b', '', ...people),
      el('span', 'd-when', message.starred ? icon('star') : null, message.time),
      el('span', 'd-subject', message.subject),
      message.label ? el('span', `d-label ${message.label[1]}`, message.label[0]) : null,
      el('span', 'd-snippet', message.snippet));
    node.setAttribute('role', 'option');
    node.ariaSelected = String(ix === at);
    node.addEventListener('click', () => { at = ix; show(); });
    return node;
  };

  const paragraphs = message => message.body.map(text => el('p', '', text));
  function drawReader(message) {
    read.classList.toggle('cards', Boolean(message?.earlier));
    if (!message) return reader.replaceChildren();
    if (!message.earlier) {
      return reader.replaceChildren(el('h3', '', message.subject),
        el('div', 'd-person', el('i', 'd-face', initials(message.from.replace(/^To /, ''))), el('div', '', el('b', '', message.from), ' ', el('span', '', message.address), el('span', 'd-to', message.place === 'sent' || message.place === 'drafts' ? 'From you' : 'To you')), el('time', '', message.time)),
        el('div', 'd-letter', ...paragraphs(message)));
    }
    const cards = message.earlier.map(([from, text, day]) => {
      const card = el('div', 'd-card', el('i', 'd-face', from === 'You' ? 'Y' : initials(from)), el('div', '', el('b', '', from), el('span', 'd-to', text)), el('time', '', day));
      return card;
    });
    reader.replaceChildren(el('h3', '', message.subject), el('p', 'd-count', `${message.earlier.length + 1} messages since ${message.earlier[0][2]}`), ...cards,
      el('div', 'd-card now', el('i', 'd-face', initials(message.from)), el('div', '', el('b', '', message.from), el('span', 'd-to', `${message.address}, to you`)), el('time', '', message.time), el('div', 'd-letter', ...paragraphs(message))));
  }

  function render() {
    const here = list();
    at = Math.max(0, Math.min(here.length - 1, at));
    const message = here[at];
    aside.replaceChildren(el('div', 'd-sidebar-top', lights(), sideTool()),
      el('h4', '', 'Inbox'), ...splits.map(([text, picture], ix) => placeRow(ix, text, picture, unread(ix) ? String(unread(ix)) : '')),
      el('h4', '', 'Mailboxes'), ...boxes.map(([to, text, picture, key]) => placeRow(to, text, picture, `G ${key}`)));
    aside.classList.toggle('going', going);
    tabs.replaceChildren(...splits.map(([text, picture], ix) => {
      const tab = button(`d-tab${words == null && place === ix ? ' on' : ''}`, text, () => go(ix), icon(picture), el('span', '', text));
      return tab;
    }));
    const count = !elsewhere() && words == null ? unread(place) : null;
    name.replaceChildren(el('b', '', title()), el('span', '', words != null ? (words ? `${here.length} found` : 'Type a few letters') : count == null ? `${here.length} here` : count ? `${count} unread` : 'Nothing unread'));
    rows.replaceChildren(...here.map(row));
    if (!here.length) rows.append(el('p', 'd-empty', words ? 'Nothing Found' : 'No Mail'));
    drawReader(message);
    root.classList.toggle('open', open && Boolean(message));
    root.classList.toggle('no-side', !side);
    root.classList.toggle('searching', words != null);
    for (const part of root.querySelectorAll('.d-needs button')) part.disabled = !message;
    starTool.classList.toggle('lit', Boolean(message?.starred));
    const chosen = rows.children[at];
    if (chosen && message) {
      // Only the list may move, not the page of the visitor.
      const { offsetTop: top, offsetHeight: height } = chosen;
      if (top < rows.scrollTop + 8) rows.scrollTop = top - 8;
      if (top + height > rows.scrollTop + rows.clientHeight - 8) rows.scrollTop = top + height - rows.clientHeight + 8;
    }
  }

  function say(text, undo) {
    clearTimeout(slipTimer);
    slip.replaceChildren(el('span', '', text), ...(undo ? [button('d-undo', '', () => act('undo'), 'Undo', el('kbd', '', 'Z'))] : []));
    slip.classList.add('on');
    slipTimer = setTimeout(() => slip.classList.remove('on'), 4000);
  }
  function tell() {
    const message = current();
    if (touched) says.textContent = message ? `${message.from}. ${message.subject}. ${open || wide() ? message.body.join(' ') : message.snippet}` : 'No mail';
  }
  /** The one that is left has been seen. */
  const seen = () => { const message = current(); if (message && touched && (open || wide())) message.unread = false; };

  function move(by) {
    const next = Math.max(0, Math.min(list().length - 1, at + by));
    if (next === at) return;
    seen();
    at = next;
    if (open) seen();
    render();
    tell();
  }
  function show() {
    touch();
    if (!current()) return;
    open = !wide();
    seen();
    render();
    tell();
  }
  function close() {
    if (open) open = false;
    else if (words != null) { words = null; field.value = ''; field.blur(); root.focus({ preventScroll: true }); }
    else if (elsewhere()) place = 0;
    else return;
    render();
  }
  function go(to) {
    if (to === 'labels') return labels();
    seen();
    place = to;
    at = 0;
    open = going = false;
    words = null;
    field.value = '';
    rows.scrollTop = 0;
    render();
    tell();
  }
  function find() {
    open = false;
    words ??= '';
    render();
    field.focus({ preventScroll: true });
  }
  function act(what) {
    touch();
    if (what === 'undo') {
      if (!last) return say('Nothing to undo');
      Object.assign(last.message, last.was);
      if (last.place !== place) { place = last.place; words = null; }
      at = list().indexOf(last.message);
      last = null;
      slip.classList.remove('on');
      render();
      return tell();
    }
    const message = current();
    if (!message) return;
    last = { message, place, was: { place: message.place, starred: message.starred } };
    if (what === 'star') message.starred = !message.starred;
    if (what === 'archive') message.place = 'done';
    if (what === 'trash' || what === 'spam') message.place = what;
    render();
    say({ star: message.starred ? 'Starred' : 'Star removed', archive: 'Done', trash: 'Moved to the trash', spam: 'Marked as spam' }[what], true);
    tell();
  }
  function touch() {
    touched = true;
    clearTimeout(intro);
  }

  const does = {
    j: () => move(1), ArrowDown: () => move(1), k: () => move(-1), ArrowUp: () => move(-1),
    Enter: show, Escape: close, e: () => act('archive'), '#': () => act('trash'), Backspace: () => act('trash'), Delete: () => act('trash'),
    '!': () => act('spam'), l: labels, s: () => act('star'), z: () => act('undo'), '/': find, r: writing, a: writing, f: writing, c: writing,
    g: () => { going = true; render(); setTimeout(() => { if (going) { going = false; render(); } }, 2000); },
  };
  const press = key => { touch(); does[key]?.(); };
  root.addEventListener('keydown', event => {
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const key = event.key.length === 1 ? event.key.toLowerCase() : event.key;
    if (event.target === field) {
      if (!['Escape', 'ArrowDown', 'ArrowUp', 'Enter'].includes(key)) return;
      event.preventDefault();
      if (key === 'Enter') { root.focus({ preventScroll: true }); show(); } else press(key);
      return;
    }
    if (going) {
      const to = key === 'i' ? 0 : boxes.find(box => box[3].toLowerCase() === key)?.[0];
      going = false;
      if (to != null) { event.preventDefault(); touch(); return go(to); }
    }
    if (!does[key]) return;
    event.preventDefault();
    press(key);
  });
  // A click replaces the clicked row, so the window itself keeps the focus.
  root.addEventListener('click', event => { touch(); if (event.target !== field && !search.contains(event.target) && !finder.contains(event.target)) root.focus({ preventScroll: true }); });
  new ResizeObserver(() => { if (wide() && open) { open = false; render(); } }).observe(root);

  // Once, when the window is first seen: some mails at the speed of a held key, and back to a conversation.
  let intro = 0;
  function play(steps) {
    if (touched || !steps.length) return;
    const [wait, by] = steps[0];
    intro = setTimeout(() => { move(by); play(steps.slice(1)); }, wait);
  }
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  if (still || !wide()) at = wide() ? 3 : 0;
  else {
    const seenOnce = new IntersectionObserver(([entry]) => {
      if (!entry.isIntersecting) return;
      seenOnce.disconnect();
      play([[900, 1], ...Array(8).fill([95, 1]), [500, -1], ...Array(5).fill([95, -1])]);
    }, { threshold: 0.35 });
    seenOnce.observe(root);
  }
  render();
  return press;
}
