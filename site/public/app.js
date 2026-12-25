import { startDemo } from './demo.js';

const press = startDemo(document.querySelector('[data-demo]'), document.querySelector('[data-demo-says]'));

// The keys under the window. Holding one repeats it, as on a keyboard.
for (const key of document.querySelectorAll('[data-key]')) {
  let timer = 0;
  const stop = () => clearTimeout(timer);
  key.addEventListener('pointerdown', event => {
    if (event.button) return;
    press(key.dataset.key);
    if (!key.dataset.repeat) return;
    const again = () => { press(key.dataset.key); timer = setTimeout(again, 70); };
    timer = setTimeout(again, 350);
  });
  for (const end of ['pointerup', 'pointerleave', 'pointercancel', 'blur']) key.addEventListener(end, stop);
  // From the keyboard there was no pointer.
  key.addEventListener('click', event => { if (!event.detail) press(key.dataset.key); });
}

for (const choice of document.querySelectorAll('[name=accent]')) {
  choice.addEventListener('change', () => { document.documentElement.dataset.accent = choice.value; });
}

// The bars grow a hundred times slower than the real thing, when they are first seen.
const times = document.querySelector('.times');
new IntersectionObserver(([entry], observer) => {
  if (!entry.isIntersecting) return;
  times.classList.add('go');
  observer.disconnect();
}, { threshold: 0.6 }).observe(times);
