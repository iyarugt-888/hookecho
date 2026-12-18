"""Original transparent micro-animations. Regenerate using Inkscape and ffmpeg."""
from math import sin, cos, pi
from pathlib import Path
from subprocess import run
from tempfile import TemporaryDirectory

BASE = Path(__file__).resolve().parent
GOLD, ROSE, IVORY = '#ffcf79', '#ff928b', '#fff1d1'
SKY, MINT, BLUE = '#8acfff', '#69f7cf', '#659aff'
FRAMES = 16
CATS = ['purr', 'love', 'nap', 'curious', 'song', 'flutter']
RADAR = ['sweep', 'ping', 'track', 'sector', 'acquire', 'spiral']
SKIES = ['sun', 'moon', 'cloudy', 'partly', 'partlynight', 'fog', 'mist', 'breeze',
         'drizzle', 'rain', 'downpour', 'sleet', 'flurry', 'snow', 'blizzard', 'thunder']


def line(d, color=IVORY, width=4, fill='none'):
    return f'<path stroke="{color}" stroke-width="{width}" fill="{fill}" d="{d}"/>'


def dot(x, y, r, color=GOLD):
    return f'<circle cx="{x}" cy="{y}" r="{r}" fill="{color}"/>'


def group(content, x=32, y=32, angle=0, scale=1, opacity=1):
    return (f'<g transform="translate({x} {y}) rotate({angle}) scale({scale}) translate(-32 -32)" '
            f'opacity="{opacity}">{content}</g>')


def cat(kind, t):
    wave = sin(2*pi*t)
    if kind == 'love':
        heart = line('M32 53 Q1 31 13 18 Q23 10 32 23 Q43 9 52 19 Q63 31 32 53Z', IVORY, 2, ROSE)
        return group(heart + line('M18 27 Q18 22 23 22', IVORY, 3), y=31-4*wave,
                     angle=8*wave, scale=.86+.12*sin(4*pi*t))
    if kind == 'purr':
        return ''.join(group(line('M16 23 Q25 14 33 23 T50 23', color, 5),
                             y=31+12*i+4*sin(2*pi*t-i), angle=-14)
                       for i, color in enumerate([GOLD, ROSE, IVORY]))
    if kind == 'nap':
        z = line('M22 21 L41 19 L23 44 L43 42', IVORY, 5)
        return ''.join(group(z, 15+33*u, 50-37*u, -8+wave*10, .45+.65*u, sin(pi*u))
                       for u in [(t+i/3)%1 for i in range(3)])
    if kind == 'curious':
        return group(line('M17 22 C17 1 56 5 44 26 Q42 30 32 34 L32 39', GOLD, 7)
                     + dot(32, 52, 4, IVORY), angle=-9+15*wave)
    if kind == 'song':
        note = line('M22 41 V17 L46 10 V34 M22 24 L46 17', ROSE, 5)
        return group(note + dot(16,42,8,IVORY) + dot(40,36,8,IVORY),
                     y=32+5*wave, angle=10*wave)
    wings = ''.join(f'<g transform="translate(32 32) scale({side*(.65+.35*cos(6*pi*t))} 1)">'
                    + line('M0 1 C-40 -38 -27 6 -13 3 C-27 17 -2 24 0 1Z', IVORY, 2, ROSE)
                    + dot(-13,-6,3,GOLD) + '</g>' for side in [-1,1])
    return group(wings + line('M32 42 V28 M32 29 L26 21 M32 29 L38 21', GOLD, 3),
                 x=32+8*wave, y=32+6*sin(4*pi*t), angle=15*wave, scale=.8)


def radar(kind, t):
    def ring(radius, opacity):
        return group(f'<circle cx="32" cy="32" r="{radius}" stroke="{MINT}" '
                     'fill="none" stroke-width="2.5"/>', opacity=opacity)
    a = 2*pi*t
    base = ring(28, .48) + ring(15, .36)
    if kind == 'ping':
        return dot(32,32,4,MINT) + ''.join(ring(6+23*u, 1-u) for u in [t,(t+.5)%1])
    if kind == 'track':
        return base + ''.join(dot(14+36*u, 46-28*u, 1+4*u, MINT) for u in [(t+i*.25)%1 for i in range(4)])
    if kind == 'acquire':
        lock = line('M9 20 V9 H20 M44 9 H55 V20 M9 44 V55 H20 M44 55 H55 V44', MINT)
        return dot(32,32,6,GOLD)+group(lock, scale=.87+.23*cos(a))
    if kind == 'spiral':
        arm = line('M33 29 Q55 8 58 38 C62 59 20 65 11 45', MINT)
        return group(arm+group(arm,angle=180)+dot(32,32,4,SKY),angle=-360*t)
    angle = 360*t if kind=='sweep' else 62*sin(a)
    fan = ''.join(group(line('M32 32 V6',MINT,4),angle=-5*i,opacity=(10-i)/10)
                  for i in range(10))
    return base + dot(41,18,4,GOLD) + group(fan,angle=angle) + dot(32,32,3,IVORY)


def sky(kind, t, still=False):
    wave = sin(2*pi*t)
    cloud = line('M17 34 C1 34 2 15 15 15 C16 0 41 0 43 15 C61 10 65 34 49 34Z',
                 '#e3edff', 3, '#647da4')
    if kind in ('sun', 'moon'):
        if kind == 'moon':
            return group(line('M40 9 C1 6 4 63 42 53 Q53 49 55 38 Q28 41 40 9Z',
                              IVORY, 2, GOLD) + dot(49,19,3,IVORY), angle=7*wave)
        rays = ''.join(group(line('M32 4 V10', GOLD, 4),angle=45*i+45*t) for i in range(8))
        return rays + dot(32,32,15,GOLD)
    if kind.startswith('partly'):
        star = sky('moon' if kind.endswith('night') else 'sun', t)
        return group(star,22,22,scale=.7)+group(cloud,36+4*wave,50,scale=.86)
    if kind=='cloudy':
        return group(cloud,25-3*wave,31,scale=.8,opacity=.7)+group(cloud,34+4*wave,49,scale=.87)
    if kind=='breeze':
        return group(line('M9 23 H36 C52 23 41 4 33 14 M6 32 H48 Q62 31 50 19 '
                          'M16 42 H37 C51 42 44 58 35 52', SKY), x=32+5*wave)
    if kind in ('fog','mist'):
        rows = 4 if kind=='fog' else 3
        return ''.join(group(line('M11 32 H53', '#c7d9eb', 5 if rows==4 else 3),
                             x=32+7*sin(i+2*pi*t),y=32+11*(i-(rows-1)/2)) for i in range(rows))
    if kind=='thunder':
        bolt = line('M30 29 L18 46 H31 L26 61 L48 39 H34 L43 29Z', GOLD, 2, GOLD)
        return cloud+group(bolt,opacity=1 if still else .52+.48*cos(pi*t)**8)
    count = {'drizzle':2, 'flurry':2, 'downpour':6, 'blizzard':6}.get(kind,4)
    flakes = ''
    for i in range(count):
        # Still precipitation must stay legible even where the loop fades out.
        u = (.36 if i%2 else .66) if still else (t+.38*i)%1
        x,y = 12+42*i/(count-1),36+22*u
        if kind in ('flurry','snow','blizzard') or (kind=='sleet' and i%2):
            flake = ''.join(group(line('M32 26 V38', IVORY, 2.6),angle=j*60) for j in range(3))
            flakes += group(flake,x+3*sin(2*pi*u),y,angle=u*60,opacity=sin(pi*u))
        else:
            flakes += group(line('M34 27 L30 37', SKY, 4),x-6*u,y,opacity=sin(pi*u))
    return cloud + flakes



# The band is inside the bottom 21 units of the dial, below the readouts.
# Fade toward the circular edge and keep the centre clear of the notification dot.
BANDS = ['shimmer', 'veil', 'gust', 'drops', 'shower', 'ice', 'dusting', 'squall', 'storm']


def rim(kind, t):
    art = ''
    for i in range(14):
        x = (i+.5)*10
        if abs(x-70)<12:
            continue
        y = 13 - .0023*(x-70)**2
        u = (t+.618*i)%1
        rise = sin(pi*u)
        if kind == 'shimmer':
            art += dot(x, y, .2+1.6*rise**5, IVORY if i%3 else GOLD)
        elif kind in ('veil','gust'):
            if i%2:
                continue
            dx = 12*(u-.5)
            art += line(f'M{x+dx-5} {y} q7 -3 14 0', '#a6cce7', 2*rise)
        elif kind=='storm' and i in (2,10):
            art += group(line('M34 25 L28 32 H36 L30 39', GOLD, 2.8),x,y,opacity=.2+.8*rise**5)
        else:
            if kind in ('dusting','drops') and i%2:
                continue
            drift = 9 if kind in ('squall','shower','storm') else 3
            if kind in ('dusting','squall') or (kind=='ice' and i%2):
                art += dot(x-drift*u, y+14*u-7, 2.5*rise, IVORY)
            else:
                art += group(line('M34 28 L30 36', SKY, 2.3),x-drift*u,y+12*u-6,opacity=rise)
    return art



# Transparent highlights painted in local coordinates over the story portraits.
def accent(kind, t):
    strength = (.5-.5*cos(2*pi*t))
    if kind=='glint':
        return group(line('M32 2 Q34 29 60 32 Q34 35 32 62 Q30 35 4 32 Q30 29 32 2Z',
                          IVORY, 1, IVORY), scale=.25+.75*strength, opacity=strength**2)
    if kind=='blush':
        return group(line('M12 45 L21 22 M28 45 L37 22 M44 45 L53 22', '#eb7667', 8),
                             opacity=.4+.44*strength, scale=.9+.1*strength)
    return ''.join(group(line('M16 16 Q29 29 18 48', IVORY, 4),
                         x=30+14*u, scale=.6+.55*u, opacity=sin(pi*u))
                   for u in [t,(t+.5)%1])

def export_still(kind, folder, tmp):
    svg = tmp/'still.svg'
    svg.write_text('<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64" '
                   'stroke-linecap="round" stroke-linejoin="round">'
                   + sky(kind, 6/FRAMES, still=True) + '</svg>')
    run(['inkscape', str(svg), '-o', str(folder/f'still_{kind}.png')], check=True)


def export(kind, folder, tmp):
    commands = []
    draw = cat if kind in CATS else radar if kind in RADAR else sky
    if kind in BANDS:
        draw = rim
    if kind in ('glint','blush','trill'):
        draw = accent
    w,h = (140,22) if kind in BANDS else (64,64)
    for i in range(FRAMES):
        (tmp/f'f{i}.svg').write_text(
            f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" '
            'stroke-linecap="round" stroke-linejoin="round">'+draw(kind,i/FRAMES)+'</svg>')
        commands.append(f'file-open:f{i}.svg;export-filename:f{i}.png;export-do;file-close')
    run(['inkscape','--shell'],cwd=tmp,input='\n'.join(commands)+'\n',text=True,check=True)
    if kind in SKIES:
        export_still(kind, folder, tmp)
    run(['ffmpeg','-y','-loglevel','error','-framerate','8','-i','f%d.png',
         '-c:v','libwebp_anim','-lossless','1','-loop','0',str(folder/f'fx_{kind}.webp')],
        cwd=tmp,check=True)


if __name__ == '__main__':
    with TemporaryDirectory() as path:
        for family, kinds in [('sky',SKIES+BANDS), ('cats',CATS+['glint','blush','trill']), ('radar',RADAR)]:
            folder = BASE/family/'drawable-nodpi'
            folder.mkdir(parents=True,exist_ok=True)
            for kind in kinds:
                export(kind,folder,Path(path))
