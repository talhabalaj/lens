// Drawn for this page, in the manner of the app's own.
const paths = {
  sidebar: '<rect x="3.5" y="5" width="17" height="14" rx="3"/><path d="M9.5 5v14M6 8.5h1M6 11h1M6 13.5h1"/>',
  compose: '<path d="M19 12.5V17a2.5 2.5 0 0 1-2.5 2.5h-9A2.5 2.5 0 0 1 5 17V8a2.5 2.5 0 0 1 2.5-2.5H12"/><path d="m10 14.2.6-2.6L18.3 4a1.3 1.3 0 0 1 1.9 1.9L12.6 13.6Z"/>',
  reply: '<path d="M10 5.5 4 11l6 5.5v-3.3c4.5 0 7.5 1.3 10 4.3-.6-5-3.7-8.4-10-8.8Z"/>',
  replyAll: '<path d="M12.5 5.5 7 11l5.5 5.5v-3.3c3.9 0 6.3 1.3 8.5 4.3-.5-5-3-8.4-8.5-8.8ZM8 5.5 2.5 11 8 16.5"/>',
  forward: '<path d="m14 5.5 6 5.5-6 5.5v-3.3c-4.5 0-7.5 1.3-10 4.3.6-5 3.7-8.4 10-8.8Z"/>',
  archive: '<rect x="3.5" y="5" width="17" height="4" rx="1"/><path d="M5 9v8a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V9M9.5 13h5"/>',
  trash: '<path d="M4.5 7h15M9 7V5.5A1.5 1.5 0 0 1 10.5 4h3A1.5 1.5 0 0 1 15 5.5V7M6.5 7l.7 11a2 2 0 0 0 2 2h5.6a2 2 0 0 0 2-2l.7-11M10 10.5v6M14 10.5v6"/>',
  spam: '<rect x="3.5" y="5" width="17" height="4" rx="1"/><path d="M5 9v8a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V9M10 12l4 4M14 12l-4 4"/>',
  tag: '<path d="M12.5 4H19a1 1 0 0 1 1 1v6.5L11.8 19.7a1.5 1.5 0 0 1-2.1 0l-5.4-5.4a1.5 1.5 0 0 1 0-2.1Z"/><circle cx="16" cy="8" r=".8"/>',
  star: '<path d="m12 3.8 2.5 5.3 5.8.8-4.2 4 1 5.8-5.1-2.8-5.1 2.8 1-5.8-4.2-4 5.8-.8Z"/>',
  search: '<circle cx="10.5" cy="10.5" r="6"/><path d="m15 15 5 5"/>',
  more: '<g fill="currentColor" stroke="none"><circle cx="6" cy="12" r="1.6"/><circle cx="12" cy="12" r="1.6"/><circle cx="18" cy="12" r="1.6"/></g>',
  inbox: '<path d="M3.5 13 6.3 6.6A1.8 1.8 0 0 1 8 5.5h8a1.8 1.8 0 0 1 1.7 1.1L20.5 13v4a2 2 0 0 1-2 2h-13a2 2 0 0 1-2-2ZM3.5 13H9a3 3 0 0 0 6 0h5.5"/>',
  bell: '<path d="M6 16.5V11a6 6 0 0 1 12 0v5.5l1.5 1h-15ZM10 20h4"/>',
  horn: '<path d="M4 10v4a1 1 0 0 0 1 1h3l9 4V5L8 9H5a1 1 0 0 0-1 1ZM8 15l1 4.5h2.5L11 16.3M20 10.5v3"/>',
  people: '<circle cx="8.5" cy="8.5" r="3"/><path d="M2.5 18c.4-3 2.7-4.5 6-4.5s5.6 1.5 6 4.5Z"/><path d="M14.8 5.8a3 3 0 1 1 .7 5.7M16.5 13.6c2.9.2 4.7 1.7 5 4.4h-4"/>',
  send: '<path d="M20.5 3.5 3.5 10.8l6.3 3.4 3.4 6.3ZM9.8 14.2l5-5"/>',
  draft: '<path d="M6 5.5A1.5 1.5 0 0 1 7.5 4H13l5 5v9.5a1.5 1.5 0 0 1-1.5 1.5h-9A1.5 1.5 0 0 1 6 18.5ZM13 4v5h5"/>',
  back: '<path d="m14.5 5.5-6.5 6.5 6.5 6.5"/>',
};
export function icon(name) {
  const holder = document.createElement('template');
  holder.innerHTML = `<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${paths[name]}</svg>`;
  return holder.content.firstChild;
}
