"""Rebuild Tabico's bitmap lettering with Inkscape and its short-text type with
fonttools and skia-pathops. None of these build tools are needed at runtime.
"""
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

import pathops
from fontTools.fontBuilder import FontBuilder
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.transformPen import TransformPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.svgLib.path import parse_path

res = Path(__file__).resolve().parents[1] / 'src/main/res'

# Separate brush digits from the finer, looping figures on the calendar.
brush = [
    'M32 11 C22 9 8 39 9 57 C9 74 21 90 35 89 C53 88 55 66 50 46 Q43 11 32 11Z',
    'M35 10 Q31 28 29 44 Q26 61 26 89',
    'M11 22 C25 1 54 7 47 31 Q41 53 10 87 Q26 83 51 87',
    'M9 16 Q26 9 47 12 L24 44 C63 37 54 106 10 84',
    'M37 10 Q14 36 9 64 Q29 65 52 62 M41 31 Q46 57 46 90',
    'M49 12 L15 11 Q14 26 10 46 C63 22 56 108 10 84',
    'M44 10 C14 27 0 79 23 88 C53 99 61 40 33 44 Q19 45 11 57',
    'M9 15 Q25 11 51 12 Q27 51 20 90',
    'M31 10 C0 10 9 36 32 48 C53 60 59 89 30 89 C0 89 8 58 31 47 C52 37 59 9 31 10Z',
    'M49 36 C52 0 14 3 10 34 C6 65 37 56 49 36 Q46 72 21 90',
]
digits = [
    'M30 11 C12 12 5 50 10 69 C16 97 51 96 51 65 C52 41 42 10 30 11Z',
    'M34 10 Q25 44 26 89',
    'M7 17 C26 0 57 10 49 33 C42 54 18 77 6 87 Q32 84 53 89',
    'M9 16 Q33 6 48 12 L21 46 C64 34 56 112 8 83',
    'M32 9 Q10 38 6 66 L54 63 M40 32 Q45 60 44 91',
    'M51 10 L15 11 L10 47 C67 19 56 111 7 81',
    'M46 9 C14 31 -5 76 23 89 C57 102 67 32 28 44 Q15 48 9 61',
    'M7 13 Q35 9 53 13 Q26 53 22 90',
    'M50 14 C29 3 9 10 7 22 C5 31 44 35 52 68 C57 93 24 99 18 75 Q13 53 50 14Z',
    'M50 34 C53 -2 14 4 8 33 C4 59 35 62 50 34 Q48 60 23 91',
]
letters = dict(
    A='M6 90 Q11 49 33 9 Q52 45 54 91 M14 54 L48 60',
    B='M12 12 L10 88 M12 13 C48 -1 62 34 13 46 C61 39 64 89 11 88',
    C='M51 18 C16 -18 -14 104 49 85',
    D='M11 10 L9 90 C56 86 69 23 11 10Z',
    E='M51 11 L16 10 L7 89 Q27 91 48 85 M12 47 L45 49',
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
    U='M12 8 C-9 98 32 108 47 64 Q54 38 54 10',
    V='M8 11 L24 89 Q46 47 52 11',
    W='M8 10 Q5 48 9 88 L32 13 L43 90 Q54 42 55 10',
    Y='M8 11 L29 49 L52 11 M29 49 L25 90',
    percent='M7 84 L53 15 M18 12 C2 10 4 39 18 37 C30 37 30 12 18 12 M43 65 C29 64 32 88 42 88 C54 89 55 66 43 65',
)

# Complications can contain decimals, speed units, degrees, signed values or shortcuts.
extra = {
    'K': 'M11 9 L8 90 M52 9 L11 50 L51 90',
    'Q': digits[0] + ' M32 68 L55 94',
    'X': 'M8 11 L52 89 M52 9 L6 88',
    'Z': 'M7 13 L52 10 L8 88 L53 86',
    '°': 'M29 8 C8 8 10 37 29 37 C47 37 49 8 29 8Z',
    '-': 'M12 53 L46 51', '+': 'M7 51 L51 50 M31 27 L29 75',
    '.': 'M26 85 L27 86', ',': 'M29 80 L22 95', '/': 'M10 88 L47 9',
    ':': 'M26 34 L27 35 M24 74 L25 75', '!': 'M30 9 L26 62 M23 86 L24 87',
    '?': 'M8 24 C19 -7 78 13 36 46 Q23 54 24 62 M23 86 L24 87',
    '·': 'M25 52 L26 53', '—': 'M5 54 L55 51',
}
small = dict(zip('0123456789', digits), **letters)
small['%'] = small.pop('percent')


def typeface():
    builder = FontBuilder(1000, isTTF=True)
    glyphs, widths, cmap = {}, {}, {}
    for key, path in {None: 'M8 10 H51 V88 H8Z', ' ': '', **small, **extra}.items():
        name = '.notdef' if key is None else f'uni{ord(key):04X}'
        if key:
            cmap[ord(key)] = cmap[ord(key.lower())] = name
        pen = TTGlyphPen(None)
        if path:
            shape = pathops.Path()
            parse_path(path, shape.getPen())
            shape.stroke(7, pathops.LineCap.ROUND_CAP, pathops.LineJoin.ROUND_JOIN, 4)
            shape.convertConicsToQuads(0.05)
            shape.simplify()
            left, _, right, _ = shape.bounds
            # Narrow punctuation and thin digits keep e.g. 100% within the raindrop.
            transform = (9, 0, 0, -10, 38 - left * 9, 900)
            shape.draw(TransformPen(Cu2QuPen(pen, 1), transform))
            widths[name] = (round(76 + (right - left) * 9), 38)
        else:
            widths[name] = (235, 0)
        glyphs[name] = pen.glyph()
    cmap[ord('−')] = cmap[ord('–')] = cmap[ord('-')]
    builder.setupGlyphOrder(list(glyphs))
    builder.setupCharacterMap(cmap)
    builder.setupGlyf(glyphs)
    builder.setupHorizontalMetrics(widths)
    builder.setupHorizontalHeader(ascent=930, descent=-130)
    builder.setupNameTable(dict(familyName='Tabico Pen', styleName='Regular',
                                fullName='Tabico Pen Regular', psName='TabicoPen-Regular'))
    builder.setupOS2(sTypoAscender=930, sTypoDescender=-130, usWinAscent=930, usWinDescent=130)
    builder.setupPost()
    builder.font['head'].created = builder.font['head'].modified = 3849984000
    builder.font.recalcTimestamp = False
    builder.save(res / 'font/tabico_pen.ttf')


def bitmaps():
    with TemporaryDirectory() as tmp:
        commands = []
        for family, paths, scale in [('chalk', dict(enumerate(brush)), 2), ('note', small, 1)]:
            for key, path in paths.items():
                file = family + ('percent' if key == '%' else str(key).lower())
                width = 12 if family == 'chalk' else 9 if str(key).isalpha() else 6
                (Path(tmp) / (file + '.svg')).write_text(
                    f'<svg xmlns="http://www.w3.org/2000/svg" width="{60*scale}" height="{100*scale}" viewBox="0 0 60 100">'
                    f'<path d="{path}" fill="none" stroke="white" stroke-width="{width}" '
                    'stroke-linejoin="round" stroke-linecap="round"/></svg>')
                dest = res / 'drawable-nodpi' / (file + '.png')
                commands.append(f'file-open:{file}.svg;export-filename:{dest};export-do;file-close')
        subprocess.run(['inkscape', '--shell'], cwd=tmp, input='\n'.join(commands)+'\n',
                       text=True, check=True)


if __name__ == '__main__':
    typeface()
    bitmaps()
