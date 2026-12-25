"""The lab's measurements as tables: medians, without each tool's first run
(a warm-up). Usage: report.py <samples.jsonl>..."""
import json
import sys
from collections import defaultdict
from statistics import median

MIB = 1024 ** 2
SHAPES = [
    ('uncapped', 1, 128 * MIB, '128 MiB'),
    ('uncapped', 1, 512 * MIB, '512 MiB'),
    ('uncapped', 1, 1024 * MIB, '1 GiB'),
    ('uncapped', 4, 256 * MIB, '4 × 64 MiB'),
    ('uncapped', 128, 8 * MIB, '128 × 64 KiB'),
    ('constrained', 1, 32 * MIB, '32 MiB, limited'),
    ('constrained', 32, 2 * MIB, '32 × 64 KiB, limited'),
]
TOOLS = ['WireFerry', 'Bytween', 'LocalSend', 'croc', 'SCP', 'rsync', 'tar-SSH', 'rclone']

runs = defaultdict(list)
for name in sys.argv[1:]:
    with open(name, encoding='utf-8') as lines:
        for row in map(json.loads, lines):
            assert row['verified'] is True, row
            if row['trial'] > 0:
                runs[row['profile'], row['files'], row['bytes'], row['tool']].append(row)

shapes = [s for s in SHAPES if (*s[:3], 'WireFerry') in runs]
assert shapes, 'no WireFerry runs'
for title, value in [
    ('Seconds until the transfer is finished', lambda r: r['seconds']),
    ('Seconds until the files are also on the disk', lambda r: r['seconds'] + r['sync']),
]:
    print(f'### {title}\n\n| | ' + ' | '.join(s[3] for s in shapes) + ' |')
    print('|---|' + '---:|' * len(shapes))
    table = {}
    for tool in TOOLS:
        for s in shapes:
            rows = runs[(*s[:3], tool)]
            assert len(rows) == 5, (tool, s, len(rows))
            table[tool, s] = median(map(value, rows))
    for tool in TOOLS:
        cells = []
        for s in shapes:
            cell = f'{table[tool, s]:.3f}'
            best = min(table[t, s] for t in TOOLS)
            cells.append(f'**{cell}**' if table[tool, s] == best else cell)
        print(f'| {tool} | ' + ' | '.join(cells) + ' |')
    print()
print("WireFerry's five runs, fastest to slowest:")
for s in shapes:
    times = [r['seconds'] for r in runs[(*s[:3], 'WireFerry')]]
    print(f'- {s[3]}: {min(times):.3f} to {max(times):.3f}')
