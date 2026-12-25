"""Adds WireFerry to Bytween's transfer lab (MIT, github.com/AppsForMac/Bytween),
checked out at the revision named in .github/workflows/benchmark.yml.

Its own tools, timing and checks stay as they are; WireFerry takes a turn in
the same rotation. Usage: add_wireferry.py <the lab's compare.py>
"""
import sys
from pathlib import Path

path = Path(sys.argv[1])
text = path.read_text(encoding='utf-8')


def change(old, new):
    global text
    if text.count(old) != 1:
        raise SystemExit(f'compare.py differs from what this was written for: {old!r}')
    text = text.replace(old, new)


change("    TOOLS=('Bytween',", "    TOOLS=('WireFerry','Bytween',")
change("        'clear': [PEER, 'plain', path],\n",
       "        'clear': [PEER, 'plain', path],\n"
       "        'WireFerry': [str(BIN / 'wireferry'), 'send', IP, '41817', path],\n")
change("receivers['LocalSend'] = Receiver(",
       "receivers['WireFerry'] = Receiver(str(BIN / 'wireferry'), 'receive', IP, '41817',"
       " str(WORK / 'WireFerry'))\n"
       "check(receivers['WireFerry'].ready.wait(10), receivers['WireFerry'].tail)\n"
       "receivers['LocalSend'] = Receiver(")
# WireFerry puts what a device sends in a folder with that device's name.
change("    if tool not in BT:\n        return Path(tool)\n",
       "    if tool == 'WireFerry':\n        return Path(tool) / 'Sender'\n"
       "    if tool not in BT:\n        return Path(tool)\n")
path.write_text(text, encoding='utf-8')
