"""Export the small ink accents and italic brush digits (Inkscape)."""
import ast
from pathlib import Path
import subprocess
import tempfile

root = Path(__file__).resolve().parent
dest = root / 'src/main/res/drawable-nodpi'
def export(name, shape, w, h, color='#ffc592'):
    with tempfile.TemporaryDirectory() as tmp:
        svg = Path(tmp)/'art.svg'
        svg.write_text(f'<svg xmlns="http://www.w3.org/2000/svg" width="{2*w}" height="{2*h}" viewBox="0 0 {w} {h}"><g stroke="{color}" fill="none" stroke-width="2.7" stroke-linecap="round" stroke-linejoin="round">{shape}</g></svg>')
        subprocess.run(['inkscape', str(svg), '-o', str(dest/(name+'.png'))], check=True)

# Reuse the tabby dial's pen strokes, with a footed one and a slight forward lean.
tree = ast.parse((root.parent/'tabico/art/lettering.py').read_text())
digits = next(ast.literal_eval(n.value) for n in tree.body
              if isinstance(n, ast.Assign) and getattr(n.targets[0], 'id', '')=='brush')
digits[1]='M13 29 Q30 16 36 11 L29 87 M12 89 Q29 87 48 86'
for i,d in enumerate(digits):
    export('chalk'+str(i), f'<path d="{d}" transform="matrix(.86 0 -.126 1 10 0)" stroke-width="11.5"/>',60,100,'white')
export('charge','<path d="M4 5 Q19 4 32 5 L32 24 Q14 23 4 24Z M35 11 L35 18"/><path fill="#ffc592" stroke="none" d="M20 6 L11 16 H17 L15 22 L25 12 H19Z"/>',39,28)
export('temp','<path d="M14 16 V6 C14 1 21 1 21 6 V16 A6 6 0 1 1 14 16Z M17.5 11 V21 M25 7 h4 M25 12 h2"/>',39,28)
export('steps','<path d="M10 18 C-2 1 19 -5 16 14 L15 17 Z M13 23 L15 22 M25 15 C20 0 41 1 30 18 Z M25 21 L27 22" fill="#ffbb91"/>',39,28)
export('dots','<g fill="#ffeacc" stroke="none"><circle cx="10" cy="11" r="6"/><circle cx="7" cy="40" r="6"/></g>',18,51)
export('rays','<path d="M11 8 L25 16 M3 28 L23 28 M10 49 L25 40" stroke-width="4"/>',30,56)
export('arc','<path d="M2 10 Q50 1 110 7 M32 12 Q69 7 94 10"/>',114,15)
export('bubble','<path d="M94 98 L102 110 L78 101 C-8 114 -19 11 55 6 C141 -3 144 73 94 98Z"/>',128,114)
