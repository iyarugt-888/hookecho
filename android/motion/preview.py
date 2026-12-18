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
    return [[p.find('AnimatedImage').get('resource'),
             *[float(p.get(k))*100/456 for k in ('x','y','width','height')]]
            for p in branch.findall('PartAnimatedImage')]

def build():
    images = {p.stem:uri(p) for p in (ANDROID/'motion').glob('*/drawable-nodpi/*.webp')}
    layouts = {}
    for key in POSITIONS:
        res = ANDROID/key/'src/main/res' if key in ('face','tabico') else ANDROID/'stories/src'/key/'res'
        group = parse(res/'raw/watchface.xml').find("Scene/Group[@name='Moments']")
        passive = group.find("BooleanConfiguration[@id='passive']/BooleanOption/Condition")
        sky = group.find("BooleanConfiguration[@id='sky']/BooleanOption/Condition/Compare/Condition")
        layouts[key] = dict(bg=uri(res/'drawable-nodpi/preview.png'),
                            actions=[parts(b) for b in passive.findall('Compare')],
                            skies={b.get('expression'):parts(b) for b in sky.findall('Compare')})
    html = Path(__file__).with_name('preview.html').read_text()
    return html.replace('/*DATA*/',json.dumps([images, layouts]))

if __name__=='__main__':
    Path(sys.argv[1]).write_text(build())
