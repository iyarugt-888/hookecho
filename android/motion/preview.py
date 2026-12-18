"""Build a standalone preview of the shipped WebP layers over sample dials."""
import base64
import json
from pathlib import Path
import sys
from xml.etree.ElementTree import parse
from motion.layers import ANDROID, POSITIONS

def uri(path):
    return "data:image/" + path.suffix[1:] + ";base64," + base64.b64encode(path.read_bytes()).decode()

def parts(branch):
    return [[p[-1].get('resource'),
             *[float(p.get(k))*100/456 for k in ('x','y','width','height')]]
            for p in branch if p.tag in ('PartAnimatedImage', 'PartImage')]

def build():
    images = {p.stem:uri(p) for p in (ANDROID/'motion').glob('*/drawable-nodpi/*.webp')}
    images.update({p.stem:uri(p) for p in (ANDROID/'motion/sky/drawable-nodpi').glob('still_*.png')})
    layouts = {}
    for key in POSITIONS:
        res = ANDROID/key/'src/main/res' if key in ('face','tabico') else ANDROID/'stories/src'/key/'res'
        group = parse(res/'raw/watchface.xml').find("Scene/Group[@name='Moments']")
        passive = group.find(".//ListConfiguration[@id='moment']/ListOption[@id='cycle']/Condition")
        mode = group.find(".//BooleanConfiguration[@id='animate_sky']")
        sky = mode.find("BooleanOption[@id='TRUE']/Condition")
        still = mode.find("BooleanOption[@id='FALSE']/Condition")
        layouts[key] = dict(bg=uri(res/'drawable-nodpi/preview.png'),
                            actions=[parts(b) for b in passive.findall('Compare')],
                            still={b.get('expression'):parts(b) for b in still.findall('Compare')},
                            skies={b.get('expression'):parts(b) for b in sky.findall('Compare')})
    html = Path(__file__).with_name('preview.html').read_text()
    return html.replace('/*DATA*/',json.dumps([images, layouts]))

if __name__=='__main__':
    Path(sys.argv[1]).write_text(build())
