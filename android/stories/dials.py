"""Regenerate the five independent WFF v2 dials from the shared layout definitions."""
import sys
from copy import deepcopy
from pathlib import Path
from xml.etree.ElementTree import Element, SubElement as add, tostring, indent, parse

src = Path(__file__).resolve().parent / 'src'
sys.path.insert(0, str(src.parent.parent))
from motion.layers import install

original = parse(src.parent.parent / 'tabico/src/main/res/raw/watchface.xml')
ink = '[CONFIGURATION.ink.0]'
accent = '[CONFIGURATION.ink.1]'
app = 'io.hookecho.HookEcho/io.hookecho.HookEcho.wear.'
# All positions are in a 456-unit circle. Dates, clocks and slots use centre coordinates.
def box(x=0, y=0, w=456, h=456):
    return dict(x=str(x), y=str(y), width=str(w), height=str(h))

def center(x, y, w, h):
    return box(x-w//2, y-h//2, w, h)

def ambient(p, value=0):
    add(p, 'Variant', mode='AMBIENT', target='alpha', value=str(value))

def enabled(p, key):
    return add(add(p,'BooleanConfiguration',id=key),'BooleanOption',id='TRUE')

def image(p, name, bounds, target=False, angle=0):
    part = add(p,'PartImage',**bounds,angle=str(angle))
    if target:
        add(part,'Launch',target=app+'MapActivity')
        add(part,'ScreenReader',stringId='open_app')
    add(part,'Image',resource=name)

def text(p, bounds, size, field, fmt='%s', color=ink, font='note', launch=None):
    part = add(p,'PartText',**bounds)
    add(part,'Localization',locales='en_US')
    if launch:
        add(part,'Launch',target=launch)
    t = add(part,'Text',align='CENTER',maxLines='1',ellipsis='TRUE')
    f = add(t,'BitmapFont' if font=='note' else 'Font',family=font,size=str(size),color=color)
    if field:
        template = add(f,'Template')
        template.text = fmt
        add(template,'Parameter',expression='['+field+']')
    else:
        f.text = fmt

def clock(p, x, y, size, stacked=False):
    group = add(p,'Group',name='Time',**box())
    ambient(group,145)
    d = add(group,'DigitalClock',**box())
    add(d,'Localization',locales='en_US')
    for sign, fmt in [(-1,'hh'),(1,'mm')]:
        cx = x if stacked else x+sign*round(size*.72)
        cy = y+sign*(size//2) if stacked else y
        t = add(d,'TimeText',**center(cx,cy,round(size*1.29),size),format=fmt,hourFormat='12',align='CENTER')
        add(t,'BitmapFont',family='chalk',size=str(size),color=ink)
    if not stacked:
        image(group,'dots',center(x,y,size//5,round(size*.57)))

def date(p,x,y,split=False):
    for field,dx,dy,w in [('DAY_OF_WEEK_S',0 if split else -48,-13 if split else 0,54),
                         ('MONTH_S',-17 if split else 9,13 if split else 0,54),
                         ('DAY',27 if split else 54,13 if split else 0,34)]:
        text(p,center(x+dx,y+dy,w,30),24,field,'%d' if field=='DAY' else '%s',launch='CALENDAR')

def details(p, am, sec, badge):
    text(p,center(*am,43,32),22,'AMPM_STRING_ENG',color=accent,launch='ALARM')
    group = add(enabled(p,'seconds'),'Group',name='Seconds',**center(*sec,48,34))
    d = add(group,'DigitalClock',**box(0,0,34,34))
    add(d,'Localization',locales='en_US')
    t = add(d,'TimeText',**box(0,0,34,34),format='ss',align='CENTER')
    add(t,'BitmapFont',family='note',size='25',color=accent)
    text(group,box(34,5,13,25),17,None,'s',accent,'SYNC_TO_DEVICE')
    image(p,'badge',center(*badge,93,32),True)

def slot(scene, i, kind, x, y, w, vertical=False):
    h = 66 if vertical else 44
    p = add(scene,'ComplicationSlot',slotId=str(i),displayName='slot'+str(i),
            supportedTypes='SHORT_TEXT MONOCHROMATIC_IMAGE SMALL_IMAGE EMPTY',
            isCustomizable='TRUE',**center(x,y,w,h))
    if kind=='temp':
        p.append(deepcopy(original.find(".//ComplicationSlot[@slotId='1']/DefaultProviderPolicy")))
        p[0].set('primaryProvider',app+'TodayTemperatureComplication')
    else:
        add(p,'DefaultProviderPolicy',defaultSystemProvider='WATCH_BATTERY' if kind=='charge' else 'STEP_COUNT',
            defaultSystemProviderType='SHORT_TEXT')
    add(p,'BoundingBox',**box(0,0,w,h))
    short = add(p,'Complication',type='SHORT_TEXT')
    short = add(short,"Group",name="Reading",**box(0,0,w,h))
    image(enabled(short,'icons'),kind,center(w//2 if vertical else 16,14 if vertical else 22,32,24))
    choices = add(short,'BooleanConfiguration',id='icons')
    # The icon toggle also gives third-party data the full width of the slot.
    for show in ('TRUE','FALSE'):
        row = add(choices,'BooleanOption',id=show)
        dx = 33 if show=='TRUE' and not vertical else 0
        rect = box(dx,25 if vertical and show=='TRUE' else (h-40)//2,w-dx,40)
        test = add(row,'Condition')
        add(add(test,'Expressions'),'Expression',name='short').text='textLength([COMPLICATION.TEXT]) <= 4'
        text(add(test,'Compare',expression='short'),rect,31,'COMPLICATION.TEXT',font='tabico_pen')
        text(add(test,'Default'),rect,21,'COMPLICATION.TEXT',font='SYNC_TO_DEVICE')
    for typ in ['MONOCHROMATIC_IMAGE','SMALL_IMAGE']:
        image(add(p,'Complication',type=typ),'[COMPLICATION.'+typ+']',center(w//2,h//2,40,40))
    text(add(p,'Complication',type='EMPTY'),box(0,0,w,h),23,None,'—',accent,'SYNC_TO_DEVICE')
    ambient(p)

def build(name):
    root = Element('WatchFace',width='456',height='456')
    labels = dict(app_name='HookEcho '+name.title(),open_app='Open HookEcho',ink='Lettering',
                  seconds='Show seconds',icons='Default slot icons',slot1='First reading',slot2='Second reading')
    config = add(root,'UserConfigurations')
    palette = add(config,'ColorConfiguration',id='ink',displayName='ink',defaultValue='honey')
    for k,colors in [('honey','#FFEBCD #FFBA88'),('rose','#FFE2E3 #FFA6C9'),
                     ('sage','#E3FAD8 #AED3AB'),('ice','#DAF6FF #97CDFB'),('paper','#FFFFFF #FFFFFF')]:
        labels[k] = k.title()
        add(palette,'ColorOption',id=k,displayName=k,colors=colors)
    for k in ('seconds','icons'):
        add(config,'BooleanConfiguration',id=k,displayName=k,defaultValue='TRUE')
    root.append(original.find('BitmapFonts'))
    scene = add(root,'Scene',backgroundColor='#000000')
    g = add(scene,'Group',name='Illustration',**box())
    ambient(g)
    if name in ('window','moon'):
        image(g,'story',box(-19,-20,496,496) if name=='window' else box(41,0,465,465),True)
        if name=='window':
            clock(scene,117,176,87,True)
            date(g,126,345,True)
            details(g,(190,126),(189,181),(208,401))
            image(g,'arc',center(113,310,92,13))
            slots=[('temp',108,280,126),('charge',190,57,119)]
        else:
            date(g,168,50,True)
            clock(scene,103,217,84,True)
            details(g,(181,152),(182,191),(182,394))
            slots=[('temp',120,337,120),('charge',130,101,118)]
    elif name=='play':
        image(g,'story',box(-3,0,464,464),True)
        clock(scene,112,196,66)
        image(g,'bubble',center(116,324,134,119))
        image(g,'arc',center(115,242,114,15),angle=-6)
        date(g,142,87,True)
        details(g,(60,136),(151,136),(212,402))
        slots=[('charge',337,114,96,True),('steps',116,322,106,True)]
    else:
        loaf=name=='loaf'
        image(g,'story',box(75,165,306,213) if loaf else box(89,166,278,294),True)
        date(g,228,44)
        clock(scene,228,113,91)
        for x,angle in [(70,0),(386,180)]:
            image(g,'rays',center(x,113,25,45),angle=angle)
        for x in (58,398):
            image(g,'paw',center(x,232 if loaf else 349,34,28))
        details(g,(77,183),(376,183),(228,354 if loaf else 408))
        slots=([('charge',166,395,108),('steps',288,395,120)] if loaf else
               [('charge',61,260,94,True),('temp',395,260,94,True)])
    for i,args in enumerate(slots,1):
        slot(scene,i,*args)
    strings=Element('resources')
    for k,v in labels.items():
        add(strings,'string',name=k).text=v
    install(root, strings, name)
    for doc,path in [(root,'raw/watchface.xml'),(strings,'values/strings.xml')]:
        indent(doc,space='    ')
        (src/name/'res'/path).write_bytes(tostring(doc,encoding='utf-8')+b'\n')

if __name__=='__main__':
    for story in ('window','loaf','moon','play','gaze'):
        build(story)
