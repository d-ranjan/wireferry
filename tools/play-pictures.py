"""Draws the Google Play pictures with Chrome.

    python -I tools\\play-pictures.py

Reads the phone's screenshots in packaging/play/screens/ and writes, in
packaging/play/, phone-1.png to phone-4.png (1080x1920: Play recommends an app
only with four or more pictures of 9:16) and feature-graphic.png (1024x500).
The words on a picture stay under a fifth of its height, and none of them say
"free", "best" or "new": Play's rules. The status bar is left out.
"""
import importlib.util
import os
import tempfile

from PIL import Image

TOOLS = os.path.dirname(os.path.abspath(__file__))
PLAY = os.path.join(os.path.dirname(TOOLS), 'packaging', 'play')
SCREENS = os.path.join(PLAY, 'screens')

# The drawing itself is the link-preview cards' (tools/share-cards.py).
specification = importlib.util.spec_from_file_location('share_cards', os.path.join(TOOLS, 'share-cards.py'))
cards = importlib.util.module_from_spec(specification)
specification.loader.exec_module(cards)

# (screenshot, words above it, where the screenshot is cut off below)
PICTURES = [
    ('devices.png', 'Phones and computers around you, in one list', 2140),
    ('chat.png', 'Files and messages, like a chat', 2140),
    ('share.png', 'Share from any app', 2140),
    ('privacy.png', 'You choose who sees your phone', 2140),
]
STATUS_BAR = 150

BACKGROUND = '''
  radial-gradient(900px 700px at 100% 0%, rgba(0, 151, 167, .6), transparent 70%),
  radial-gradient(800px 700px at 0% 100%, rgba(0, 151, 167, .3), transparent 70%),
  #0a1f24'''

PHONE_STYLE = '''
* { margin: 0; box-sizing: border-box; }
html, body { width: 1080px; height: 1920px; overflow: hidden; }
body { font-family: "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif; color: #fff; background: %s; }
h1 { height: 372px; padding: 0 90px; display: grid; place-items: center; text-align: center;
  font-size: 72px; line-height: 1.12; font-weight: 700; letter-spacing: -.02em; text-wrap: balance; }
img { display: block; width: 960px; margin: 0 auto; border-radius: 36px 36px 0 0;
  box-shadow: 0 30px 90px rgba(0, 0, 0, .5), 0 0 0 2px rgba(255, 255, 255, .1); }
''' % BACKGROUND

BANNER_STYLE = '''
* { margin: 0; box-sizing: border-box; }
html, body { width: 1024px; height: 500px; overflow: hidden; }
body { font-family: "Segoe UI Variable Display", "Segoe UI", system-ui, sans-serif; color: #fff; background: %s;
  display: flex; flex-direction: column; align-items: center; justify-content: center; text-align: center; }
.brand { display: flex; align-items: center; gap: 26px; }
.brand img { width: 118px; height: 118px; border-radius: 28px; box-shadow: 0 16px 50px rgba(0, 0, 0, .4); }
.brand b { font-size: 84px; font-weight: 700; letter-spacing: -.02em; }
p { margin-top: 34px; font-size: 38px; line-height: 1.3; color: #d6ecef; text-wrap: balance; max-width: 760px; }
''' % BACKGROUND


def page(style, body):
    return f'<!DOCTYPE html><html><head><meta charset="utf-8"><style>{style}</style></head><body>{body}</body></html>'


def without_transparency(path):
    """Play takes PNGs only without an alpha channel."""
    Image.open(path).convert('RGB').save(path, optimize=True)


def main():
    browser = cards.chrome()
    logo = cards.data_uri(os.path.join(cards.SITE, 'logo.svg'), 'image/svg+xml')
    with tempfile.TemporaryDirectory() as folder:
        for number, (screen, words, bottom) in enumerate(PICTURES, 1):
            picture = Image.open(os.path.join(SCREENS, screen)).convert('RGB')
            cut = os.path.join(folder, screen)
            picture.crop((0, STATUS_BAR, picture.width, bottom)).save(cut)
            body = f'<h1>{words}</h1><img src="{cards.data_uri(cut, "image/png")}" alt="">'
            out = os.path.join(PLAY, f'phone-{number}.png')
            cards.shoot(browser, page(PHONE_STYLE, body), out, 1080, 1920, folder)
            without_transparency(out)
            print('drew', os.path.basename(out))
        body = f'''<div class="brand"><img src="{logo}" alt=""><b>WireFerry</b></div>
<p>Send files and messages between the phones and computers around you</p>'''
        out = os.path.join(PLAY, 'feature-graphic.png')
        cards.shoot(browser, page(BANNER_STYLE, body), out, 1024, 500, folder)
        without_transparency(out)
        print('drew', os.path.basename(out))


if __name__ == '__main__':
    main()
