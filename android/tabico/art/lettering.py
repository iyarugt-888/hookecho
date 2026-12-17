"""Rebuild the white alpha glyphs for Watch Face Format using Inkscape."""
from pathlib import Path
from tempfile import TemporaryDirectory
import subprocess

digits = [
    'M30 11 C10 15 -3 80 26 88 C58 99 55 8 30 11Z',
    'M36 10 Q24 43 24 89',
    'M10 22 C24 1 54 9 46 32 Q43 48 10 87 Q28 84 49 88',
    'M10 15 Q24 8 47 13 L22 46 C69 34 50 108 10 83',
    'M35 10 Q14 33 8 64 L51 62 M40 31 Q45 55 43 89',
    'M47 12 L15 11 L10 46 C65 20 53 109 10 83',
    'M43 9 C17 21 -2 79 22 88 C49 99 63 40 32 44 Q19 45 11 55',
    'M9 15 Q24 12 50 11 Q26 53 21 89',
    'M45 14 C17 -2 -1 23 21 39 C43 55 60 81 36 89 C9 96 -3 57 45 14Z',
    'M48 36 C51 1 14 2 10 34 C6 65 37 56 48 36 Q45 71 21 90',
]
letters = dict(
    A='M6 88 Q11 44 31 10 Q49 37 52 90 M12 62 L47 59',
    B='M12 12 L10 88 M12 13 C48 -1 62 34 13 46 C61 39 64 89 11 88',
    C='M51 18 C16 -18 -14 104 49 85',
    D='M11 10 L9 90 C56 86 69 23 11 10Z',
    E='M49 13 L13 11 L9 89 L46 85 M12 47 L41 45',
    F='M48 12 L13 11 L10 89 M14 45 L42 46',
    G='M48 18 C8 -19 -11 113 39 85 Q52 72 49 50 L31 55 M49 51 L50 90',
    H='M13 9 L10 88 M50 13 L47 89 M11 48 L48 45',
    I='M29 11 L26 89 M10 10 L49 12 M10 89 L46 87',
    J='M48 13 C48 84 31 114 8 72 M21 11 L52 12',
    L='M16 10 L10 89 L48 86',
    M='M6 89 L12 11 L30 52 L48 11 L54 88',
    N='M8 89 L12 10 L48 89 L52 11',
    O=digits[0], P='M12 90 L14 12 C66 -1 57 57 14 50',
    R='M12 90 L14 12 C66 -1 57 57 14 50 L50 87',
    S='M49 19 C25 -7 -7 26 24 45 C74 72 35 104 9 81',
    T='M7 14 L53 11 M30 13 L26 90',
    U='M11 10 C-4 119 54 109 50 11',
    V='M8 11 L24 89 Q46 47 52 11',
    W='M7 10 L11 89 L32 30 L45 88 L54 10',
    Y='M8 11 L29 49 L52 11 M29 49 L25 90',
    percent='M7 84 L53 15 M18 12 C2 10 4 39 18 37 C30 37 30 12 18 12 M43 65 C29 64 32 88 42 88 C54 89 55 66 43 65',
)
out = Path(__file__).resolve().parents[1] / 'src/main/res/drawable-nodpi'
with TemporaryDirectory() as tmp:
    commands = []
    for name, paths, stroke in [('chalk', dict(enumerate(digits)), 12),
                                ('note', dict(list(enumerate(digits)) + list(letters.items())), 7)]:
        for key, path in paths.items():
            file = name + str(key).lower()
            (Path(tmp) / (file + '.svg')).write_text(
                f'<svg xmlns="http://www.w3.org/2000/svg" width="{120 if name == "chalk" else 60}" height="{200 if name == "chalk" else 100}" viewBox="0 0 60 100">'
                f'<path d="{path}" fill="none" stroke="white" stroke-width="{stroke}" '
                'stroke-linejoin="round" stroke-linecap="round"/></svg>')
            commands.append(f'file-open:{file}.svg;export-filename:{out}/{file}.png;export-do;file-close')
    subprocess.run(['inkscape', '--shell'], cwd=tmp, input='\n'.join(commands)+'\n', text=True, check=True)
