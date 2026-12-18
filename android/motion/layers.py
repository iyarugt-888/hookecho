"""Install the same passive and weather layers into every WFF source, idempotently."""
from copy import deepcopy
from pathlib import Path
from xml.etree.ElementTree import Element, SubElement as add, parse, indent, tostring
from motion.art import CATS, RADAR

ANDROID = Path(__file__).resolve().parents[1]
# Local clearances measured in the 456-unit dial. Each tuple is center x, y and size.
# Keep the two layers separate from the editable slots and from the clock.
POSITIONS = {
    'tabico': ((409, 235, 34), (218, 91, 35)),
    'face':   ((109, 76, 38), (347, 76, 38)),
    'window': ((187, 225, 38), (316, 70, 54)),
    'loaf':   ((285, 185, 40), (332, 191, 39)),
    'moon':   ((245, 157, 37), (262, 109, 38)),
    'play':   ((190, 265, 35), (221, 155, 37)),
    'gaze':   ((105, 207, 35), (228, 182, 39)),
}

# https://developer.android.com/reference/wear-os/wff/common/attributes/source-type#weather-condition
WEATHER = {2:'cloudy', 3:'fog', 4:'downpour', 5:'blizzard', 6:'rain', 7:'snow',
           8:'sun', 9:'thunder', 10:'sleet', 11:'flurry', 12:'drizzle', 13:'mist', 15:'breeze'}


BAND = {
    'sun':'shimmer', 'moon':'shimmer', 'partly':'shimmer', 'partlynight':'shimmer',
    'cloudy':'veil', 'fog':'veil', 'mist':'veil', 'breeze':'gust',
    'drizzle':'drops', 'rain':'shower', 'downpour':'shower', 'sleet':'ice',
    'flurry':'dusting', 'snow':'dusting', 'blizzard':'squall', 'thunder':'storm',
}


def conditions():
    for code, effect in WEATHER.items():
        yield effect, f'[WEATHER.CONDITION] == {code}'
    # The daytime clear branch shares the sunny artwork.
    yield 'clear', '[WEATHER.CONDITION] == 1 && [WEATHER.IS_DAY]'
    yield 'moon', '[WEATHER.CONDITION] == 1 && ![WEATHER.IS_DAY]'
    yield 'partly', '[WEATHER.CONDITION] == 14 && [WEATHER.IS_DAY]'
    yield 'partlynight', '[WEATHER.CONDITION] == 14 && ![WEATHER.IS_DAY]'


def add_animation(parent, key, bounds):
    x, y, width, height = bounds
    part = add(parent, 'PartAnimatedImage', x=str(x-width//2), y=str(y-height//2),
               width=str(width), height=str(height), name=key)
    add(part, 'AnimationController', play='ON_VISIBLE', repeat='TRUE', resumePlayBack='FALSE')
    add(part, 'AnimatedImage', resource='fx_'+key, format='WEBP')


def enable(group, key):
    return add(add(group, 'BooleanConfiguration', id=key), 'BooleanOption', id='TRUE')


# Eye catchlights, cheeks and the outside of the muzzle in each individual drawing.
# The original Tabico permits several different portraits, so leave its features clear.
PORTRAITS = {
    'window': ((312,245), (385,218), (298,275), (412,242), (412,310)),
    'loaf':   ((179,240), (234,231), (161,262), (250,251), (271,288)),
    'moon':   ((275,211), (339,225), (262,230), (361,251), (396,280)),
    'play':   ((338,257), (397,286), (318,270), (400,309), (424,343)),
    'gaze':   ((198,248), (275,243), (170,273), (299,272), (330,295)),
}


def branches(parent, choices, position, portrait=None):
    condition = add(parent, 'Condition')
    expressions = add(condition, 'Expressions')
    for name, rule in choices:
        add(expressions, 'Expression', name=name).text = rule
        branch = add(condition, 'Compare', expression=name)
        key = 'sun' if name=='clear' else name
        x, y, size = position
        add_animation(branch, key, (x, y, size, size))
        if portrait and key in ('curious', 'love', 'purr'):
            if key == 'curious':
                for x, y in portrait[:2]:
                    add_animation(branch, 'glint', (x,y,13,13))
            if key == 'love':
                for x, y in portrait[2:4]:
                    add_animation(branch, 'blush', (x,y,24,16))
            if key == 'purr':
                add_animation(branch, 'trill', (*portrait[4],28,32))
        if key in BAND:
            add_animation(branch, BAND[key], (228, 442, 140, 22))


def install(root, strings, name):
    config = root.find('UserConfigurations')
    scene = root.find('Scene')
    for old in scene.findall("Group[@name='Moments']"):
        scene.remove(old)
    group = Element('Group', name='Moments', x='0', y='0', width='456', height='456')
    scene.insert(list(scene).index(scene.find('ComplicationSlot')), group)
    add(group,'Variant',mode='AMBIENT',target='alpha',value='0')
    for key, label in [('passive','Radar motion' if name=='face' else 'Cat moments'),
                       ('sky','Wear OS weather')]:
        if config.find(f"*[@id='{key}']") is None:
            add(config,'BooleanConfiguration',id=key,displayName=key,defaultValue='TRUE')
        if strings.find(f"string[@name='{key}']") is None:
            add(strings,'string',name=key).text=label

    # Preserve the original toggle IDs and defaults on upgrades.
    action, weather = POSITIONS[name]
    states = RADAR if name=='face' else CATS
    labels = dict(moment="Favorite animation", cycle="Cycle every 10 seconds",
                  slow="Cycle every minute", animate_sky="Animate weather")
    titles = (["Sweep", "Ping", "Track", "Sector", "Acquire", "Spiral"] if name == "face"
              else ["Purr", "Heartbeat", "Sleep", "Curiosity", "Song", "Butterfly"])
    labels.update(zip(states, titles))
    for key, value in labels.items():
        node = strings.find(f"string[@name='{key}']")
        if node is None:
            node = add(strings, "string", name=key)
        node.text = value
    for key in ("moment", "animate_sky"):
        old = config.find(f"*[@id='{key}']")
        if old is not None:
            config.remove(old)
    options = add(config, "ListConfiguration", id="moment", displayName="moment", defaultValue="cycle")
    for key in ["cycle", "slow", *states]:
        add(options, "ListOption", id=key, displayName=key)
    add(config, "BooleanConfiguration", id="animate_sky", displayName="animate_sky", defaultValue="TRUE")

    def container(parent, title):
        return add(parent, "Group", name=title, x="0", y="0", width="456", height="456")

    selector = add(container(enable(group, "passive"), "Animation"), "ListConfiguration", id="moment")
    for key, expr in [("cycle", "floor([SECOND] / 10)"), ("slow", "([MINUTE] % 6)")]:
        option = add(selector, "ListOption", id=key)
        branches(option, [(state, f"{expr} == {i}") for i,state in enumerate(states)],
                 action, PORTRAITS.get(name))
    # A pinned option has no clock expression. It plays only its own layers.
    for state, branch in zip(states, selector[0].findall("Condition/Compare")):
        pinned = container(add(selector, "ListOption", id=state), state)
        pinned.extend(deepcopy(list(branch)))

    valid = add(enable(group,'sky'),'Condition')
    add(add(valid,'Expressions'),'Expression',name='ready').text = (
        '[WEATHER.IS_AVAILABLE] && ![WEATHER.IS_ERROR]')
    ready = container(add(valid, "Compare", expression="ready"), "Local weather")
    mode = add(ready, "BooleanConfiguration", id="animate_sky")
    animated = add(mode, "BooleanOption", id="TRUE")
    branches(animated, conditions(), weather)
    still = deepcopy(animated[0])
    for branch in still.findall("Compare"):
        icon = branch[0]
        del branch[:]
        add(add(branch, "PartImage", **icon.attrib), "Image", resource="still_"+icon.get("name"))
    add(mode, "BooleanOption", id="FALSE").append(still)


def update(name):
    src = ANDROID / name / 'src/main/res' if name in ('tabico','face') else ANDROID / 'stories/src' / name / 'res'
    xml, values = src/'raw/watchface.xml', src/'values/strings.xml'
    root, labels = parse(xml).getroot(), parse(values).getroot()
    install(root, labels, name)
    for obj, path in [(root,xml),(labels,values)]:
        indent(obj, space='    ')
        path.write_bytes(tostring(obj, encoding='utf-8')+b'\n')


if __name__ == '__main__':
    for name in POSITIONS:
        update(name)
