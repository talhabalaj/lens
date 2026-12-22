// A small replica of the app window: the mail moves through a fixed line. It plays by itself
// until the visitor takes over. The mail is the app's own sample mail.

const mail = (from, subject, snippet, time, body, extra = {}) => ({ from, subject, snippet, time, body, ...extra });

const splits = [
  { name: 'Primary', mail: [
    mail('Harbour Rail', 'Your seat for 14 January', 'Coach C, seat 42, departing 07:48.', '16:33', ['Your booking is confirmed.', 'Wednesday 14 January. Departs 07:48, arrives 11:20. Coach C, seat 42.', 'Changes are free until 18:00 the evening before you travel.']),
    mail('Tomás Rivera', 'Dinner on the 27th?', 'Eight of us so far. Bring nothing except an opinion about dessert.', '16:10', ['Are you around on the 27th? There are eight of us so far.', 'Bring nothing except an opinion about dessert.', 'T'], { unread: true }),
    mail('Amara Okafor', 'Signed copy attached', 'Both signatures are in place. The only change is the notice period.', '14:15', ['Hello,', 'Both signatures are in place. The only change from the draft you saw is the notice period in section 4, which is now 60 days instead of 30.', 'Amara'], { unread: true }),
    mail('Priya Shah', 'Notes from the pilot call', 'They want to start with one team of six, not the whole floor.', '13:52', ['Hi,', 'They want to start with one team of six, not the whole floor. That suits us: we learn more and break less.', 'Start date is the 12th. I will write up the scope tonight.', 'Priya'], { unread: true, earlier: [['Priya Shah', 'The pilot call is on Thursday. Is there anything you want me to ask?', '18 Dec'], ['You', 'Ask how many people start, and who decides at the end.', '18 Dec']] }),
    mail('Amara Okafor', 'Invoice for December', 'Eleven hours, less than quoted. Payable by the end of January.', '12:43', ['Hello,', 'December came to eleven hours, a little less than quoted. It is payable by the end of January.', 'Amara']),
    mail('Lena Fischer', 'Release moved to Monday', 'Nothing is wrong. I would rather not ship into a weekend.', '11:20', ['Release moves to Monday.', 'Nothing is wrong with the build. I would rather not ship into a weekend with half of us travelling.', 'Lena'], { unread: true }),
    mail('Mei Tanaka', 'Second pass on the onboarding screens', 'I cut the first step entirely. Nobody I watched read it.', '10:48', ['Hey,', 'I cut the first step entirely. Nobody I watched read it, and nothing broke without it.', 'Mei']),
    mail('Priya Shah', 'Room booked for Thursday', 'The room is booked for 10:30.', '10:02', ['Hi,', 'The room is booked for Thursday at 10:30. I moved the second item to the end so we can finish early if it runs long.', 'Priya'], { unread: true }),
    mail('Mei Tanaka', 'Icons are in the shared folder', 'All of them are drawn on the same grid now.', '09:39', ['All the icons are in the shared folder.', 'They are drawn on the same grid now, so they line up at small sizes.', 'Mei']),
  ] },
  { name: 'Updates', mail: [
    mail('City Library', 'Two books are due on Friday', 'You can renew both online. Nobody else is waiting for them.', '15:05', ['Two books are due on Friday.', 'You can renew both online. Nobody else is waiting for them.'], { unread: true }),
    mail('Eastside Power', 'Your meter reading is in', 'You used 12% less than last December.', '11:31', ['We received your meter reading.', 'You used 12% less than last December.'], { unread: true }),
    mail('Harbour Climbing', 'Closed on the 25th and 26th', 'We open again on the 27th with new routes.', '09:12', ['We are closed on the 25th and 26th.', 'We open again on the 27th with new routes on the north wall.']),
  ] },
  { name: 'Promotions', mail: [
    mail('Small Systems', 'Why your cache is lying to you', 'A short tour of staleness, and one trick that costs nothing.', '12:00', ['This week: a short tour of staleness.', 'Most caches are wrong some of the time, and most of the time that is fine. The trick is to know which reads care.'], { unread: true }),
    mail('The Long Table', 'Six soups for the week after', 'Built from leftovers, ranked by how little washing up they leave.', '08:30', ['Six soups for the week after the holidays, built from leftovers.', 'The winner uses one pot and no blender.']),
    mail('Paper Maps', 'The valley that was drawn twice', 'Two surveyors, one river, and a border that moved.', 'Mon 21', ['Two surveyors mapped the same river a year apart. They disagreed by four kilometres, and for sixty years so did the border.']),
  ] },
];

const el = (tag, className, ...children) => {
  const node = document.createElement(tag);
  if (className) node.className = className;
  node.append(...children.filter(child => child != null));
  return node;
};

export function startDemo(root, says) {
  const reduce = matchMedia('(prefers-reduced-motion: reduce)');
  const at = splits.map(() => 0);
  at[0] = 2;
  let split = 0, open = false, unfolded = false, mine = false;

  const above = el('div', 'd-rows d-above'), line = el('div', 'd-line'), below = el('div', 'd-rows d-below');
  const reader = el('div', 'd-reader'), tabs = el('div', 'd-tabs'), rail = el('div', 'd-rail');
  const lights = el('div', 'd-lights', el('i'), el('i'), el('i'));
  const bar = el('div', 'd-bar', lights, tabs, el('span', 'd-name', 'Lens'));
  const keys = el('div', 'd-keybar');
  root.append(bar, el('div', 'd-window', above), line, el('div', 'd-under', rail, below, reader), keys);

  const list = () => splits[split].mail;
  const unread = ix => splits[ix].mail.filter(message => message.unread).length;

  const row = ix => {
    const message = list()[ix];
    const node = el('div', `d-row${message.unread ? ' new' : ''}`,
      el('b', '', message.from), el('span', 'd-text', el('strong', '', message.subject), ' ', message.snippet), el('time', '', message.time));
    node.addEventListener('click', () => { take(); go(ix); });
    return node;
  };

  const key = (name, does, run) => {
    const node = el('button', 'd-key', el('b', '', name), el('span', '', does));
    node.type = 'button';
    node.tabIndex = -1;
    node.addEventListener('click', () => { take(); run(); });
    return node;
  };
  const hints = () => open
    ? [key('Esc', 'Back', close), key('J', 'Next', () => go(at[split] + 1)), key('K', 'Previous', () => go(at[split] - 1)), ...(list()[at[split]].earlier ? [key('O', 'All', unfold)] : [])]
    : [key('Enter', 'Open', show), key('J', 'Next', () => go(at[split] + 1)), key('K', 'Previous', () => go(at[split] - 1)), key('→', 'Group', () => turn(1))];

  const splitButton = ix => {
    const count = unread(ix);
    const node = el('button', ix === split ? 'on' : '', splits[ix].name, count ? el('b', '', String(count)) : null);
    node.type = 'button';
    node.tabIndex = -1;
    node.addEventListener('click', () => { take(); turn(ix - split); });
    return node;
  };

  function render() {
    const ix = at[split], message = list()[ix], count = unread(split);
    const rows = [ix - 2, ix - 1].map(other => other >= 0 ? row(other) : el('div', 'd-row'));
    above.replaceChildren(...rows);
    below.replaceChildren(...list().slice(ix + 1).map((_, offset) => row(ix + 1 + offset)));
    const people = message.earlier ? `and you, ${message.earlier.length + 1} messages` : '';
    line.replaceChildren(
      el('div', 'd-split', el('strong', '', splits[split].name), el('span', '', count ? `${count} unread` : 'All read')),
      el('div', 'd-from', el('strong', '', message.from), el('span', 'd-people', people), el('time', '', message.time)),
      el('div', 'd-subject', el('strong', '', message.subject), el('p', '', message.snippet)),
      el('div', 'd-hints', ...hints()));
    keys.replaceChildren(...hints());
    tabs.replaceChildren(...splits.map((_, other) => splitButton(other)));
    rail.replaceChildren(...splits.map((_, other) => other).filter(other => other !== split).map(splitButton));
    root.classList.toggle('open', open);
    if (open) {
      const parts = (message.earlier || []).map(([from, text, day]) => {
        const part = el('details', 'd-part', el('summary', '', el('b', '', from), el('span', '', text), el('time', '', day)), el('p', '', text));
        part.querySelector('summary').tabIndex = -1;
        part.open = unfolded;
        return part;
      });
      reader.replaceChildren(...parts, el('article', 'd-letter', el('header', '', el('b', '', message.from), el('span', '', 'to you'), el('time', '', message.time)), ...message.body.map(text => el('p', '', text))));
    } else {
      reader.replaceChildren();
    }
  }

  const slide = (node, frames, duration) => {
    if (!reduce.matches) node.animate(frames, { duration, easing: 'cubic-bezier(0.23, 1, 0.32, 1)' });
  };

  function go(ix) {
    const from = at[split];
    ix = Math.max(0, Math.min(list().length - 1, ix));
    if (ix === from) return;
    at[split] = ix;
    unfolded = false;
    if (open) list()[ix].unread = false;
    render();
    const way = ix > from ? 1 : -1;
    const height = below.firstElementChild?.offsetHeight || 40;
    for (const rows of open ? [above, reader] : [above, below]) slide(rows, [{ transform: `translateY(${way * height}px)` }, { transform: 'none' }], 200);
    for (const part of [line.children[1], line.children[2]]) slide(part, [{ transform: `translateY(${way * 28}px)`, opacity: 0 }, { transform: 'none', opacity: 1 }], 200);
    tell();
  }
  function show() {
    if (open) return;
    open = true;
    list()[at[split]].unread = false;
    render();
    slide(reader, [{ transform: 'translateY(24px)', opacity: 0 }, { transform: 'none', opacity: 1 }], 260);
    tell();
  }
  function close() {
    if (!open) return;
    open = unfolded = false;
    render();
    slide(below, [{ transform: 'translateY(24px)', opacity: 0 }, { transform: 'none', opacity: 1 }], 200);
  }
  function unfold() {
    unfolded = !unfolded;
    render();
  }
  function turn(by) {
    split = (split + by + splits.length) % splits.length;
    open = unfolded = false;
    render();
    tell();
  }
  function tell() {
    if (!mine) return;
    const message = list()[at[split]];
    says.textContent = open ? `${message.from}. ${message.subject}. ${message.body.join(' ')}` : `${message.from}. ${message.subject}. ${message.snippet}`;
  }
  function take() {
    mine = true;
    clearTimeout(timer);
  }

  const does = {
    j: () => go(at[split] + 1), ArrowDown: () => go(at[split] + 1),
    k: () => go(at[split] - 1), ArrowUp: () => go(at[split] - 1),
    Enter: show, o: () => open && unfold(), Escape: close,
    ArrowRight: () => turn(1), ArrowLeft: () => turn(-1),
  };
  root.addEventListener('keydown', event => {
    if (event.metaKey || event.ctrlKey || event.altKey) return;
    const run = does[event.key.length === 1 ? event.key.toLowerCase() : event.key];
    if (!run) return;
    event.preventDefault();
    take();
    // Clicks replace the clicked button, so the window itself keeps the focus.
    root.focus({ preventScroll: true });
    run();
  });
  root.addEventListener('click', () => root.focus({ preventScroll: true }));

  // Plays while it is on screen, until the visitor does something.
  const script = [[1800, () => go(3)], [1500, show], [2600, unfold], [2400, () => go(4)], [2000, close], [900, () => go(5)], [700, () => go(6)], [1300, () => turn(1)], [1500, () => go(1)], [1500, () => turn(-1)], [1200, () => go(4)], [600, () => go(3)], [600, () => go(2)]];
  let step = 0, timer = 0;
  function play() {
    clearTimeout(timer);
    if (mine || reduce.matches) return;
    timer = setTimeout(() => { script[step][1](); step = (step + 1) % script.length; play(); }, script[step][0]);
  }
  new IntersectionObserver(([entry]) => entry.isIntersecting ? play() : clearTimeout(timer), { threshold: 0.4 }).observe(root);
  render();
}
