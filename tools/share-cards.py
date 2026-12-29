"""Draws the website's link-preview pictures with Chrome.

    python -I tools\\share-cards.py

Writes website/share/<page>.png (1200x630, what WhatsApp, X, Facebook and
Slack show for a shared link), website/icon-180.png (the home-screen icon
for phones) and the 512x512 icon F-Droid shows, under fastlane/. Run it again
after changing a card's text below, the logo, or
docs/images/window-dark.png.
"""
import base64
import os
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SITE = os.path.join(ROOT, 'website')
OUT = os.path.join(SITE, 'share')
STORE_ICON = os.path.join(ROOT, 'fastlane', 'metadata', 'android', 'en-US', 'images', 'icon.png')

# (file name, label, title, line under it, icon from guides/index.html or None)
CARDS = [
    ('home', None, 'Send anything to the devices around you',
     'Files, folders and messages between PCs and phones on the same network.', None),
    ('cowork', 'Guide', 'Work on a folder together',
     'Keep a folder the same on two PCs, with no cloud.', 'cowork.html'),
    ('contacts', 'Guide', 'Contacts and privacy',
     'Choose who can see you and send you files.', 'contacts.html'),
    ('confirm-device', 'Guide', 'Confirming a device',
     'When a device needs confirming again, and how.', 'confirm-device.html'),
    ('send-to-many', 'Guide', 'Sending to many at once',
     'Send the same files to several devices in one go.', 'send-to-many.html'),
    ('phone', 'Guide', 'Sharing from your phone',
     'Use WireFerry from any app on your phone.', 'phone.html'),
    ('faster', 'Guide', 'Faster transfers',
     'Get the most from your Wi-Fi.', 'faster.html'),
    ('guides', 'Guides', 'How to use WireFerry',
     'Step-by-step guides, with pictures of every screen.', None),
]

STYLE = '''
* { margin: 0; box-sizing: border-box; }
html, body { width: 1200px; height: 630px; overflow: hidden; }
body {
  position: relative;
  font-family: "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif;
  color: #fff;
  background:
    radial-gradient(900px 600px at 100% 0%, rgba(0, 151, 167, .55), transparent 70%),
    radial-gradient(700px 500px at 0% 100%, rgba(0, 151, 167, .25), transparent 70%),
    #0a1f24;
}
.brand { position: absolute; left: 72px; top: 64px; display: flex; align-items: center; gap: 18px; }
.brand img { width: 64px; height: 64px; border-radius: 16px; }
.brand b { font-size: 34px; font-weight: 700; letter-spacing: -.01em; }
.text { position: absolute; left: 72px; top: 196px; width: 560px; }
.label { display: inline-block; margin-bottom: 18px; padding: 6px 14px; border-radius: 999px;
  background: rgba(255, 255, 255, .12); color: #9fe6ee; font-size: 20px; font-weight: 600;
  letter-spacing: .06em; text-transform: uppercase; }
h1 { font-size: 60px; line-height: 1.08; font-weight: 700; letter-spacing: -.02em; text-wrap: balance; }
p { margin-top: 22px; font-size: 27px; line-height: 1.35; color: #cfe3e6; text-wrap: pretty; }
.foot { position: absolute; left: 72px; bottom: 56px; display: flex; gap: 28px; font-size: 22px; color: #9fe6ee; font-weight: 600; }
.foot span { display: flex; align-items: center; gap: 9px; }
.foot svg { width: 24px; height: 24px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }
.url { position: absolute; right: 64px; bottom: 56px; font-size: 22px; color: #7fa7ad; }
.shot { position: absolute; left: 690px; top: 86px; width: 640px; border-radius: 14px;
  box-shadow: 0 30px 80px rgba(0, 0, 0, .5), 0 0 0 1px rgba(255, 255, 255, .08); }
.badge { position: absolute; right: 120px; top: 150px; width: 300px; height: 300px; border-radius: 72px;
  display: grid; place-items: center; background: rgba(255, 255, 255, .08);
  box-shadow: inset 0 0 0 2px rgba(159, 230, 238, .25); }
.badge svg { width: 150px; height: 150px; fill: #9fe6ee; }
.bigbolt { position: absolute; right: 110px; top: 140px; width: 320px; height: 320px; border-radius: 76px;
  box-shadow: 0 30px 80px rgba(0, 0, 0, .45); }
'''

FOOT = '''<div class="foot">
  <span><svg viewBox="0 0 24 24"><path d="M12 20.5s-7.5-4.6-7.5-10.2A4.3 4.3 0 0 1 12 7.6a4.3 4.3 0 0 1 7.5 2.7c0 5.6-7.5 10.2-7.5 10.2z"/></svg>Free</span>
  <span><svg viewBox="0 0 24 24"><path d="M2.5 9a14 14 0 0 1 19 0M5.5 12.3a9.5 9.5 0 0 1 13 0M8.7 15.6a5 5 0 0 1 6.6 0M3 3l18 18"/></svg>Offline</span>
  <span><svg viewBox="0 0 24 24"><rect x="5" y="10.5" width="14" height="10" rx="2"/><path d="M8 10.5V8a4 4 0 0 1 8 0v2.5"/></svg>Encrypted</span>
</div>'''


def data_uri(path, kind):
    with open(path, 'rb') as f:
        return f'data:{kind};base64,' + base64.b64encode(f.read()).decode()


def guide_icons():
    """The icon of each guide's card on the Guides page, by its link."""
    page = open(os.path.join(SITE, 'guides', 'index.html'), encoding='utf-8').read()
    return dict(re.findall(r'<a class="card" href="([^"]+)">\s*<span class="ico">(<svg.*?</svg>)', page, re.S))


def chrome():
    for p in [os.path.expandvars(r'%ProgramFiles%\Google\Chrome\Application\chrome.exe'),
              os.path.expandvars(r'%ProgramFiles(x86)%\Microsoft\Edge\Application\msedge.exe'),
              shutil.which('chrome'), shutil.which('google-chrome'), shutil.which('chromium')]:
        if p and os.path.exists(p):
            return p
    sys.exit('Chrome or Edge is needed to draw the cards.')


def shoot(browser, html, out, w, h, tmp):
    page = os.path.join(tmp, 'card.html')
    with open(page, 'w', encoding='utf-8') as f:
        f.write(html)
    subprocess.run([browser, '--headless=new', '--disable-gpu', '--hide-scrollbars',
                    '--force-device-scale-factor=1', f'--user-data-dir={os.path.join(tmp, "profile")}',
                    f'--window-size={w},{h}', f'--screenshot={out}', 'file:///' + page.replace('\\', '/')],
                   check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def main():
    os.makedirs(OUT, exist_ok=True)
    logo = data_uri(os.path.join(SITE, 'logo.svg'), 'image/svg+xml')
    shot = data_uri(os.path.join(ROOT, 'docs', 'images', 'window-dark.png'), 'image/png')
    icons = guide_icons()
    browser = chrome()
    with tempfile.TemporaryDirectory() as tmp:
        for name, label, title, line, icon in CARDS:
            if name == 'home':
                art = f'<img class="shot" src="{shot}" alt="">'
            elif icon:
                art = f'<div class="badge">{icons[icon]}</div>'
            else:
                art = f'<img class="bigbolt" src="{logo}" alt="">'
            lab = f'<span class="label">{label}</span>' if label else ''
            html = f'''<!DOCTYPE html><html><head><meta charset="utf-8"><style>{STYLE}</style></head><body>
<div class="brand"><img src="{logo}" alt=""><b>WireFerry</b></div>
<div class="text">{lab}<h1>{title}</h1><p>{line}</p></div>
{art}
{FOOT}
<div class="url">wireferry.drhost.in</div>
</body></html>'''
            shoot(browser, html, os.path.join(OUT, name + '.png'), 1200, 630, tmp)
            print('drew share/' + name + '.png')
        for out, size in [(os.path.join(SITE, 'icon-180.png'), 180), (STORE_ICON, 512)]:
            html = f'''<!DOCTYPE html><html><head><style>* {{ margin: 0 }} html, body {{ width: {size}px; height: {size}px; overflow: hidden; background: #0097a7 }}
img {{ display: block; width: {size}px; height: {size}px }}</style></head><body><img src="{logo}" alt=""></body></html>'''
            shoot(browser, html, out, size, size, tmp)
            print('drew ' + os.path.relpath(out, ROOT))


if __name__ == '__main__':
    main()
