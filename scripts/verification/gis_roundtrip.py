"""Make the GIS round-trip fixture, and check what HookEcho wrote from it with GDAL.

    gis_roundtrip.py make  <dir>              write the source files
    gis_roundtrip.py check <dir> <written>    read HookEcho's GeoJSON back and compare
    gis_roundtrip.py hashes <dir>             SHA-256 of every file
    gis_roundtrip.py make-crs  <dir>          one zipped shapefile in each of several projections
    gis_roundtrip.py check-crs <written>      the same checks for those (HOOKECHO_GIS_IN)

GDAL (through pyogrio) and PROJ (through pyproj) are the independent implementation: they write
the shapefile, KML and KMZ from the reference, and they read HookEcho's output. Needs
`pip install pyogrio pyproj shapely`. Everything is computed from constants, and written with
fixed timestamps, so the same GDAL writes the same bytes.
"""
import hashlib
import json
import os
import sys
import zipfile

import numpy as np
import pyogrio
import pyproj
import shapely
from shapely.geometry import LineString, MultiLineString, MultiPoint, MultiPolygon, Point, Polygon

UTM = "EPSG:26914"  # NAD83 / UTM zone 14N, metres
STAMP = (2026, 1, 1, 0, 0, 0)
# How far a vertex may land from the reference, in metres on the ground. Shapefile and GeoJSON
# carry doubles. GDAL writes KML at 15 significant digits.
TOLERANCE_M = {"geojson": 0.001, "shp": 0.001, "kml": 0.001, "kmz": 0.001}


def layers():
    """Three projected layers: (name, geometries, fields). Metres in UTM 14N, near Norman, OK."""
    x, y = 640_000.0, 3_900_000.0
    sirens = [Point(x + 1234.567 * i, y + 987.654 * i) for i in range(4)]
    sirens.append(MultiPoint([(x - 500.25, y - 250.75), (x - 750.5, y - 125.125)]))
    roads = [
        LineString([(x, y), (x + 5000.5, y + 250.25), (x + 9000, y - 100.125)]),
        MultiLineString([[(x, y + 4000), (x + 3000, y + 4000)], [(x + 3500, y + 4100), (x + 7000, y + 4200)]]),
    ]
    hole = [(x + 2000, y + 2000), (x + 2000, y + 3000), (x + 3000, y + 3000), (x + 3000, y + 2000)]
    districts = [
        Polygon([(x, y), (x + 8000, y), (x + 8000, y + 6000), (x, y + 6000)], [hole]),
        MultiPolygon([
            Polygon([(x - 9000, y), (x - 6000, y), (x - 6000, y + 3000), (x - 9000, y + 3000)]),
            Polygon([(x - 5000, y), (x - 4000, y), (x - 4000, y + 1000), (x - 5000, y + 1000)]),
        ]),
    ]
    text = lambda *v: np.array(v, dtype=object)
    return [
        ("sirens", sirens, {
            "NAME": text("Siren 1", "Caf\u00e9 & <Co>", "\u6771", "S-4", "Pair"),
            "POP": np.array([5000, 0, -7, 2_000_000_000, 12], dtype="int64"),
            "HEIGHT": np.array([12.5, 0.125, 1e-3, 33.0, 7.25]),
        }),
        ("roads", roads, {
            "NAME": text("Route 9", "Split road"),
            "LANES": np.array([2, 4], dtype="int64"),
        }),
        ("districts", districts, {
            "NAME": text("With a hole", "Two islands"),
            "AREA_KM2": np.array([47.0, 10.0]),
        }),
    ]


def to_lonlat(geoms):
    t = pyproj.Transformer.from_crs(UTM, "OGC:CRS84", always_xy=True)
    return [shapely.transform(g, lambda p: np.column_stack(t.transform(p[:, 0], p[:, 1]))) for g in geoms]


STYLES = {
    # ABGR, as KML has it: line, fill.
    "sirens": ("ff0000ff", None, 1.0),
    "roads": ("ffff8000", None, 3.0),
    "districts": ("cc00a0ff", "4000a0ff", 2.0),
}


def styled_kml():
    """The reference as hand-written KML: ids, folders, shared styles, a typed schema."""
    esc = lambda s: str(s).replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
    coords = lambda c: " ".join(f"{p[0]:.15g},{p[1]:.15g},0" for p in c)

    def shape(g):
        if hasattr(g, "geoms"):
            return "<MultiGeometry>" + "".join(shape(p) for p in g.geoms) + "</MultiGeometry>"
        if g.geom_type == "Polygon":
            ring = lambda tag, r: f"<{tag}><LinearRing><coordinates>{coords(r.coords)}</coordinates></LinearRing></{tag}>"
            return "<Polygon>" + ring("outerBoundaryIs", g.exterior) + "".join(ring("innerBoundaryIs", r) for r in g.interiors) + "</Polygon>"
        return f"<{g.geom_type}><coordinates>{coords(g.coords)}</coordinates></{g.geom_type}>"

    out = ['<?xml version="1.0" encoding="UTF-8"?>\n<kml xmlns="http://www.opengis.net/kml/2.2"><Document><name>Fixture</name>']
    for name, geoms, fields in layers():
        line, fill, width = STYLES[name]
        poly = f"<PolyStyle><color>{fill}</color></PolyStyle>" if fill else ""
        out.append(f'<Style id="{name}"><LineStyle><color>{line}</color><width>{width}</width></LineStyle>{poly}<IconStyle><color>{line}</color></IconStyle></Style>')
        kinds = {k: "int" if v.dtype.kind == "i" else "double" if v.dtype.kind == "f" else "string" for k, v in fields.items()}
        out.append(f'<Schema name="{name}" id="{name}_schema">' + "".join(f'<SimpleField name="{k}" type="{t}"/>' for k, t in kinds.items()) + "</Schema>")
    for name, geoms, fields in layers():
        out.append(f"<Folder><name>{name}</name>")
        for i, g in enumerate(to_lonlat(geoms)):
            data = "".join(f'<SimpleData name="{k}">{esc(v[i])}</SimpleData>' for k, v in fields.items())
            out.append(f'<Placemark id="{name}.{i}"><name>{esc(fields["NAME"][i])}</name><styleUrl>#{name}</styleUrl>'
                       f'<ExtendedData><SchemaData schemaUrl="#{name}_schema">{data}</SchemaData></ExtendedData>{shape(g)}</Placemark>')
        out.append("</Folder>")
    out.append("</Document></kml>\n")
    return "\n".join(out)


def zip_into(path, files):
    with zipfile.ZipFile(path, "w") as z:
        for name, data in files:
            info = zipfile.ZipInfo(name, STAMP)
            info.compress_type = zipfile.ZIP_DEFLATED
            z.writestr(info, data)


def make(where):
    os.makedirs(where, exist_ok=True)
    os.environ["SOURCE_DATE_EPOCH"] = "1767225600"
    bundle, features, projected = [], [], []
    for name, geoms, fields in layers():
        wkb = shapely.to_wkb(np.array(geoms, dtype=object))
        kind = {"sirens": "MultiPoint", "roads": "MultiLineString", "districts": "MultiPolygon"}[name]
        multi = {"MultiPoint": MultiPoint, "MultiLineString": MultiLineString, "MultiPolygon": MultiPolygon}[kind]
        if name == "sirens":  # a shapefile holds points or multipoints, not both
            wkb = shapely.to_wkb(np.array([g if hasattr(g, "geoms") else multi([g]) for g in geoms], dtype=object))
        path = os.path.join(where, f"{name}.shp")
        pyogrio.raw.write(path, wkb, list(fields.values()), list(fields), geometry_type=kind if name == "sirens" else "Unknown",
                          crs=UTM, driver="ESRI Shapefile", ENCODING="UTF-8")
        for ext in ("shp", "shx", "dbf", "prj", "cpg"):
            side = os.path.join(where, f"{name}.{ext}")
            data = bytearray(open(side, "rb").read())
            if ext == "dbf":
                data[1:4] = bytes([126, 1, 1])  # the date it was written
            bundle.append((f"{name}.{ext}", bytes(data)))
            os.remove(side)
        for target, shapes in ((features, to_lonlat(geoms)), (projected, geoms)):
            for i, g in enumerate(shapes):
                props = {k: v[i].item() if hasattr(v[i], "item") else v[i] for k, v in fields.items()}
                target.append({"type": "Feature", "id": f"{name}.{i}", "properties": {**props, "layer": name},
                               "geometry": json.loads(shapely.to_geojson(g))})
    zip_into(os.path.join(where, "layers.zip"), bundle)
    dump = lambda f, doc: open(os.path.join(where, f), "w", encoding="utf-8").write(json.dumps(doc, ensure_ascii=False, indent=1) + "\n")
    dump("reference.geojson", {"type": "FeatureCollection", "features": features})
    dump("projected.geojson", {"type": "FeatureCollection",
                               "crs": {"type": "name", "properties": {"name": "urn:ogc:def:crs:EPSG::26914"}}, "features": projected})
    kml = styled_kml()
    open(os.path.join(where, "layers.kml"), "w", encoding="utf-8").write(kml)
    zip_into(os.path.join(where, "layers.kmz"), [("doc.kml", kml.encode())])


def worst_metres(a, b):
    """The largest distance between matching vertices, or None when the shapes differ in kind."""
    def parts(g):
        """Rings and lines with their start and direction taken out: neither is geometry."""
        out = []
        for p in getattr(g, "geoms", [g]):
            if p.geom_type == "Polygon":
                rings = [p.exterior, *p.interiors]
                out.append([shapely.normalize(Polygon(r)).exterior.coords[:-1] for r in rings])
            else:
                out.append([list(p.coords)])
        return out
    pa, pb = parts(a), parts(b)
    if [[len(r) for r in p] for p in pa] != [[len(r) for r in p] for p in pb]:
        return None
    geod, worst = pyproj.Geod(ellps="GRS80"), 0.0
    for ra, rb in zip([r for p in pa for r in p], [r for p in pb for r in p]):
        for u, v in zip(ra, rb):
            worst = max(worst, geod.inv(u[0], u[1], v[0], v[1])[2])
    return worst


def check(where, written):
    """One line per source format: features, ids, fields, layer, style and the worst vertex."""
    reference = json.load(open(os.path.join(where, "reference.geojson"), encoding="utf-8"))["features"]
    single = lambda t: t.replace("Multi", "")
    ok = True
    for source in ("geojson", "projected", "shp", "kml", "kmz", "app"):
        path = os.path.join(written, f"{source}.geojson")
        if source == "app" and not os.path.exists(path):  # written by hookecho's tests, not wxdata's
            continue
        if not os.path.exists(path):
            print(f"{source:10} not written")
            ok = False
            continue
        problems = []
        # GDAL first: it has to open the file and agree about what is in it.
        meta, _, wkb, columns = pyogrio.raw.read(path)
        got = json.load(open(path, encoding="utf-8"))["features"]
        table = dict(zip(meta["fields"], columns))
        if meta["crs"] not in ("EPSG:4326", "OGC:CRS84"):
            problems.append(f"CRS {meta['crs']}")
        if len(wkb) != len(reference):
            problems.append(f"{len(wkb)} features, not {len(reference)}")
        by_name = {f["properties"].get("NAME"): (i, f) for i, f in enumerate(got)}
        worst = 0.0
        for want in reference:
            p = want["properties"]
            i, f = by_name.get(p["NAME"], (None, None))
            if f is None:
                problems.append(f"no {p['NAME']!r}")
                continue
            a, b = shapely.from_geojson(json.dumps(want["geometry"])), shapely.from_wkb(wkb[i])
            if single(a.geom_type) != single(b.geom_type):
                problems.append(f"{p['NAME']}: {a.geom_type} became {b.geom_type}")
                continue
            d = worst_metres(a, b)
            if d is None:
                problems.append(f"{p['NAME']}: parts or vertices differ")
            else:
                worst = max(worst, d)
            for k, v in p.items():
                # GDAL gives a column with gaps as doubles, so the type is read from the JSON.
                if source in ("kml", "kmz") and k == "layer":  # a KML layer is a Folder
                    k = "folder"
                raw = f["properties"].get(k)
                have = table[k][i] if k in table else None
                if type(raw) is not type(v) or raw != v or have != v:
                    problems.append(f"{p['NAME']}.{k}: {v!r} became {raw!r} (GDAL reads {have!r})")
            fid = f.get("id")
            if source == "shp":  # a shapefile's only identity is its record number
                if fid != int(want["id"].split(".")[1]):
                    problems.append(f"{p['NAME']}: id {fid!r}")
            elif fid != want["id"]:
                problems.append(f"{p['NAME']}: id {want['id']!r} became {fid!r}")
            if source in ("kml", "kmz"):
                line, fill, width = STYLES[p["layer"]]
                rgb = lambda c: "#" + c[6:8] + c[4:6] + c[2:4]
                expect = {"stroke": rgb(line), "stroke-width": width, "stroke-opacity": round(int(line[:2], 16) / 255, 3)}
                if fill:
                    expect |= {"fill": rgb(fill), "fill-opacity": round(int(fill[:2], 16) / 255, 3)}
                for k, v in expect.items():
                    if f["properties"].get(k) != v:
                        problems.append(f"{p['NAME']}: {k} {v!r} became {f['properties'].get(k)!r}")
            outer = b.geoms[0] if hasattr(b, "geoms") else b
            if outer.geom_type == "Polygon" and not shapely.is_ccw(outer.exterior):
                problems.append(f"{p['NAME']}: outer ring is clockwise (RFC 7946 wants counterclockwise)")
        limit = TOLERANCE_M.get(source, TOLERANCE_M["geojson"])
        if worst > limit:
            problems.append(f"a vertex is {worst:.4f} m off, over {limit} m")
        print(f"{source:10} {len(wkb)} features, worst vertex {worst * 1000:.4f} mm: " + ("ok" if not problems else f"{len(problems)} problems"))
        for line in problems:
            print("    " + line)
        ok &= not problems
    return ok


# Projections people hand over, with a place inside each. An old datum has to be refused (read as a
# modern one it lands tens of metres off), and so does a projection the app has no formulas for.
CRS = {
    "utm60n_dateline": ("EPSG:32660", 179.9, 51.9), "utm33s": ("EPSG:32733", 15.0, -22.5),
    "state_plane_ok_ft": ("EPSG:2268", -97.4, 35.3), "conus_albers": ("EPSG:5070", -97.4, 35.3),
    "canada_lambert": ("EPSG:3978", -106.6, 52.1), "etrs89_utm32": ("EPSG:25832", 9.0, 48.8), "europe_laea": ("EPSG:3035", 10.0, 51.0),
    "web_mercator": ("EPSG:3857", 151.2, -33.9), "nad27_utm14": ("EPSG:26714", -97.4, 35.3),
}
REFUSED = {"nad27_utm14", "europe_laea"}


def crs_shape(code, lon, lat):
    """A 20 km square and a number, in `code`'s own units, and the same in longitude, latitude."""
    out = pyproj.Transformer.from_crs("OGC:CRS84", code, always_xy=True)
    back = pyproj.Transformer.from_crs(code, "OGC:CRS84", always_xy=True)
    x, y = out.transform(lon, lat)
    d = 10_000 / pyproj.CRS(code).axis_info[0].unit_conversion_factor
    ring = [(x - d, y - d), (x + d, y - d), (x + d, y + d), (x - d, y + d), (x - d, y - d)]
    return Polygon(ring), [back.transform(*p) for p in ring]


def make_crs(where):
    os.makedirs(where, exist_ok=True)
    for name, (code, lon, lat) in CRS.items():
        shape, _ = crs_shape(code, lon, lat)
        path = os.path.join(where, f"{name}.shp")
        pyogrio.raw.write(path, shapely.to_wkb(np.array([shape], dtype=object)), [np.array([7.25]), np.array(["\u6771"], dtype=object)],
                          ["DEPTH", "NAME"], geometry_type="Polygon", crs=code, driver="ESRI Shapefile", ENCODING="UTF-8")
        sides = [f"{name}.{e}" for e in ("shp", "shx", "dbf", "prj", "cpg")]
        zip_into(os.path.join(where, f"{name}.zip"), [(s, open(os.path.join(where, s), "rb").read()) for s in sides])
        for s in sides:
            os.remove(os.path.join(where, s))


def check_crs(written):
    ok, geod = True, pyproj.Geod(ellps="GRS80")
    for name, (code, lon, lat) in CRS.items():
        path = os.path.join(written, name)
        if os.path.exists(path + ".error"):
            said, good = "refused: " + open(path + ".error", encoding="utf-8").read(), name in REFUSED
        elif not os.path.exists(path + ".geojson"):
            said, good = "not written", False
        else:
            meta, _, wkb, columns = pyogrio.raw.read(path + ".geojson")
            table = {k: v[0] for k, v in zip(meta["fields"], columns)}
            got, (_, want) = shapely.from_wkb(wkb[0]), crs_shape(code, lon, lat)
            points = list(got.exterior.coords) if got.geom_type == "Polygon" else [c for g in got.geoms for c in g.exterior.coords]
            worst = max(min(geod.inv(*w, *p[:2])[2] for p in points) for w in want)
            good = worst < 0.001 and table == {"DEPTH": 7.25, "NAME": "\u6771"} and name not in REFUSED
            said = f"worst corner {worst * 1000:.4f} mm, attributes {table}"
        print(f"{name:18} {code:11} {'ok' if good else 'PROBLEM'}: {said}")
        ok &= good
    return ok


def main(argv):
    if len(argv) >= 2 and argv[0] == "make":
        make(argv[1])
    elif len(argv) == 3 and argv[0] == "check":
        return 0 if check(argv[1], argv[2]) else 1
    elif len(argv) == 2 and argv[0] == "make-crs":
        make_crs(argv[1])
    elif len(argv) == 2 and argv[0] == "check-crs":
        return 0 if check_crs(argv[1]) else 1
    elif len(argv) == 2 and argv[0] == "hashes":
        for f in sorted(os.listdir(argv[1])):
            data = open(os.path.join(argv[1], f), "rb").read()
            print(hashlib.sha256(data).hexdigest(), len(data), f)
    else:
        print(__doc__)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
