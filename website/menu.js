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

// The Download button in the top bar gets this system's file, on every page.
// Linux (.deb, .rpm or AppImage) and systems without an app keep the link to the choices.
(function () {
  var ua = navigator.userAgent, version = '0.2.4';
  // An iPad asking for the desktop site also says Macintosh; it has a touch screen.
  // Android asking for it says Linux; its main pointer is a finger, not a mouse.
  var android = /Android/i.test(ua) || /Linux/i.test(ua) && matchMedia('(pointer: coarse)').matches;
  // Older or 32-bit Windows has an installer of its own.
  var oldWindows = /Windows NT (?!10)/.test(ua) || /Windows NT/.test(ua) && !/Win64|WOW64/.test(ua);
  var file = android ? 'WireFerry-' + version + '.apk'
    : /Macintosh/.test(ua) && !(navigator.maxTouchPoints > 1) ? 'WireFerry-' + version + '.dmg'
    : /Windows NT/.test(ua) ? 'WireFerry-Setup-' + version + (oldWindows ? '-win7-x86' : '') + '.exe' : '';
  if (file) document.querySelector('.nav .btn-small').href =
    'https://github.com/d-ranjan/wireferry/releases/download/v' + version + '/' + file;
})();
