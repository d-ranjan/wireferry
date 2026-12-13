// The menu button on narrow screens, on every page (without scripts it stays hidden).
(function () {
  var nav = document.querySelector('.nav'), btn = nav.querySelector('.menu-btn'), menu = document.getElementById('site-menu');
  btn.hidden = false;
  function set(open) {
    nav.classList.toggle('open', open);
    btn.setAttribute('aria-expanded', open ? 'true' : 'false');
    btn.setAttribute('aria-label', open ? 'Close menu' : 'Menu');
  }
  btn.addEventListener('click', function () { set(!nav.classList.contains('open')); });
  menu.addEventListener('click', function (e) { if (e.target.closest('a')) set(false); });
  document.addEventListener('click', function (e) { if (!nav.contains(e.target)) set(false); });
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape' && nav.classList.contains('open')) { set(false); btn.focus(); }
  });
  matchMedia('(min-width: 821px)').addEventListener('change', function () { set(false); });
})();
