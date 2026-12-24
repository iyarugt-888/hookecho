//! KML and KMZ import (ROADMAP_NEW I1 steps 3 and 4), into the same [`GisFeature`] GeoJSON and
//! Shapefile import produce, so drawing, click popups, zoom-to-fit, remembering and export all
//! work on it unchanged.
//!
//! KML is XML, and this reads it the way the rest of the crate reads the XML it meets (S3
//! listings, TFR details): by tag, without a general XML parser. That is enough for the shapes
//! KML can carry — every `Placemark`'s `Point`, `LineString`, `LinearRing` and `Polygon` (with
//! holes), however deeply a `MultiGeometry` or `Folder` nests them — plus its `name`,
//! `description` and `ExtendedData` (`Data`/`value` pairs and schema `SimpleData`) as attributes,
//! its `id`, and the innermost `Folder` holding it as a `folder` attribute. `SimpleData` takes the
//! type its `Schema` declares. The shapes of a `MultiGeometry` stay one feature.
//! Namespace prefixes (`kml:Placemark`), comments, CDATA sections and the five predefined
//! entities are handled. Line, fill and icon colours, opacities and widths, inline or through a
//! `styleUrl` in the same document, become the attributes of the simplestyle convention other
//! tools read (`stroke`, `stroke-opacity`, `stroke-width`, `fill`, `fill-opacity`,
//! `marker-color`). Icon images, overlays, tours and `gx:` tracks are not read, and altitudes are
//! dropped. Network links are never fetched; inside a KMZ, a link to another KML of the
//! same archive is read as part of it (see [`parse_kmz`]). KML coordinates are WGS 84 by
//! definition, so there is nothing to reproject.
//!
//! A KMZ is a zip archive holding a KML (conventionally `doc.kml`) and its icons. [`parse_kmz`]
//! finds that KML with the crate's small [`crate::zip`] reader, which checks every offset and
//! length against the archive and caps the inflated size so a hostile archive cannot drive an
//! unbounded allocation.

use crate::gis::{Geometry, GisFeature};
use std::collections::HashMap;

/// Every placemark shape in a KML document.
pub fn parse(kml: &str) -> anyhow::Result<Vec<GisFeature>> {
    parse_noted(kml).map(|(features, _)| features)
}

/// [`parse`], with what the person should be told about anything left out.
pub fn parse_noted(kml: &str) -> anyhow::Result<(Vec<GisFeature>, Vec<String>)> {
    let mut left = LeftOut::default();
    let features = read_doc(&clean(kml), None, &mut left)?;
    Ok((features, left.notes()))
}

/// What a document held that did not come in.
#[derive(Default)]
struct LeftOut {
    /// Placemarks with a shape none of whose coordinates could be used.
    placemarks: usize,
    /// Coordinates that are not a longitude and latitude.
    positions: usize,
    /// The document ends before its closing tag.
    cut_short: bool,
    /// `NetworkLink` targets that were not read.
    links: Vec<String>,
}

impl LeftOut {
    fn notes(self) -> Vec<String> {
        let mut out = Vec::new();
        let s = |n: usize| if n == 1 { "" } else { "s" };
        if self.placemarks > 0 {
            let n = self.placemarks;
            out.push(format!("{n} placemark{} had no usable shape", s(n)));
        }
        if self.positions > 0 {
            let n = self.positions;
            out.push(format!(
                "{n} coordinate{} not a longitude and latitude and {} left out",
                if n == 1 { " was" } else { "s were" },
                if n == 1 { "was" } else { "were" }
            ));
        }
        if self.cut_short {
            out.push("the file has no closing </kml>, so its end may be missing".to_string());
        }
        if !self.links.is_empty() {
            let n = self.links.len();
            let shown: Vec<&str> = self.links.iter().take(3).map(String::as_str).collect();
            out.push(format!(
                "{n} linked file{} not read: {}{}",
                s(n),
                shown.join(", "),
                if n > shown.len() { ", …" } else { "" }
            ));
        }
        out
    }
}

/// The placemarks of a [`clean`]ed document. `layer` names their layer when no folder does.
fn read_doc(doc: &str, layer: Option<&str>, left: &mut LeftOut) -> anyhow::Result<Vec<GisFeature>> {
    anyhow::ensure!(
        doc.contains("<kml") || doc.contains("<Placemark") || doc.contains("<Document"),
        "not a KML document"
    );
    left.cut_short |= doc.contains("<kml") && !doc.contains("</kml>");
    let styles = Styles::of(doc);
    let types = schema_types(doc);
    let folders = folders(doc);
    let mut out = Vec::new();
    let mut from = 0;
    while let Some((start, content)) = open_tag(doc, "Placemark", from) {
        let end = doc[content..]
            .find("</Placemark>")
            .map(|j| content + j)
            .ok_or_else(|| anyhow::anyhow!("the KML ends in the middle of a placemark"))?;
        from = end;
        let placemark = &doc[content..end];
        let mut properties = serde_json::Map::new();
        if let Some(name) = first_text(placemark, "name") {
            properties.insert("name".into(), name.into());
        }
        if let Some(d) = first_text(placemark, "description") {
            properties.insert("description".into(), d.into());
        }
        for (k, v) in extended_data(placemark, &types) {
            properties.entry(k).or_insert(v);
        }
        let folder = folders
            .iter()
            .filter(|f| f.span.contains(&start))
            .min_by_key(|f| f.span.len())
            .map(|f| f.name.as_str())
            .or(layer);
        if let Some(folder) = folder {
            properties
                .entry("folder".to_string())
                .or_insert(folder.into());
        }
        for (k, v) in styles.of_placemark(placemark).attributes() {
            properties.entry(k.to_string()).or_insert(v);
        }
        let id = attribute(doc, start, content, "id")
            .filter(|id| !id.is_empty())
            .map(serde_json::Value::String);
        let shapes = geometries(placemark, &mut left.positions);
        if shapes.is_empty() && placemark.contains("<coordinates") {
            left.placemarks += 1;
        }
        for geometry in crate::gis::combine(shapes) {
            out.push(GisFeature {
                id: id.clone(),
                geometry,
                properties: properties.clone(),
            });
        }
    }
    Ok(out)
}

/// One `Folder`: its name, and the bytes of the document it covers.
struct Folder {
    name: String,
    span: std::ops::Range<usize>,
}

/// Every named folder, nested ones included.
fn folders(doc: &str) -> Vec<Folder> {
    let mut out = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut at = 0;
    loop {
        let start = open_tag(doc, "Folder", at);
        let close = doc[at..].find("</Folder>").map(|j| at + j);
        match (start, close) {
            (Some((i, content)), c) if c.is_none_or(|c| i < c) => {
                open.push(content);
                at = content;
            }
            (_, Some(c)) => {
                if let Some(content) = open.pop() {
                    // Its own name, not that of something inside it.
                    let body = &doc[content..c];
                    let own = ["<Folder", "<Placemark"]
                        .iter()
                        .filter_map(|t| body.find(t))
                        .min()
                        .unwrap_or(body.len());
                    if let Some(name) = first_text(&body[..own], "name") {
                        out.push(Folder {
                            name,
                            span: content..c,
                        });
                    }
                }
                at = c + "</Folder>".len();
            }
            _ => return out,
        }
    }
}

/// The type each `SimpleField` of the document's schemas declares, by field name. A name two
/// schemas give different types is left as text.
fn schema_types(doc: &str) -> HashMap<String, String> {
    let mut out: HashMap<String, String> = HashMap::new();
    for schema in elements(doc, "Schema") {
        for tag in schema.split("<SimpleField").skip(1) {
            let end = tag.find('>').unwrap_or(tag.len());
            let get = |a| attribute(tag, 0, end, a);
            if let (Some(name), Some(kind)) = (get("name"), get("type")) {
                let slot = out.entry(name).or_insert_with(|| kind.clone());
                if *slot != kind {
                    *slot = "string".to_string();
                }
            }
        }
    }
    out
}

/// `text` as the schema type `kind`; text that does not read as that type stays text.
fn typed(text: String, kind: Option<&str>) -> serde_json::Value {
    let value = match kind {
        Some("int" | "uint" | "short" | "ushort" | "long" | "ulong") => {
            text.parse::<i64>().ok().map(serde_json::Value::from)
        }
        Some("float" | "double") => text
            .parse::<f64>()
            .ok()
            .and_then(serde_json::Number::from_f64)
            .map(serde_json::Value::Number),
        Some("bool") => match text.as_str() {
            "1" | "true" => Some(true.into()),
            "0" | "false" => Some(false.into()),
            _ => None,
        },
        _ => None,
    };
    value.unwrap_or(serde_json::Value::String(text))
}

/// What a KML style says, as far as it is kept. Colours are KML's `aabbggrr`.
#[derive(Default, Clone)]
struct Style {
    line: Option<[u8; 4]>,
    width: Option<f64>,
    fill: Option<[u8; 4]>,
    /// `PolyStyle` `fill` or `outline` set to 0.
    no_fill: bool,
    no_outline: bool,
    icon: Option<[u8; 4]>,
}

/// A KML colour as red, green, blue, alpha.
fn kml_color(s: &str) -> Option<[u8; 4]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 8 {
        return None;
    }
    let [a, b, g, r] = u32::from_str_radix(s, 16).ok()?.to_be_bytes();
    Some([r, g, b, a])
}

impl Style {
    fn read(style: &str) -> Self {
        let part = |tag: &str| elements(style, tag).into_iter().next();
        let color = |p: Option<&str>| p.and_then(|p| kml_color(&first_text(p, "color")?));
        let (line, poly) = (part("LineStyle"), part("PolyStyle"));
        let off = |tag: &str| poly.and_then(|p| first_text(p, tag)).as_deref() == Some("0");
        Style {
            line: color(line),
            width: line
                .and_then(|l| first_text(l, "width")?.parse().ok())
                .filter(|w: &f64| w.is_finite()),
            fill: color(poly),
            no_fill: off("fill"),
            no_outline: off("outline"),
            icon: color(part("IconStyle")),
        }
    }

    /// `self`, with `over` winning wherever it says something.
    fn under(self, over: Style) -> Style {
        Style {
            line: over.line.or(self.line),
            width: over.width.or(self.width),
            fill: over.fill.or(self.fill),
            no_fill: over.no_fill || self.no_fill,
            no_outline: over.no_outline || self.no_outline,
            icon: over.icon.or(self.icon),
        }
    }

    /// As simplestyle attributes.
    fn attributes(&self) -> Vec<(&'static str, serde_json::Value)> {
        let hex = |c: [u8; 4]| format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]).into();
        let alpha = |c: [u8; 4]| ((f64::from(c[3]) / 255.0 * 1000.0).round() / 1000.0).into();
        let mut out = Vec::new();
        if let Some(c) = self.line {
            out.push(("stroke", hex(c)));
            out.push(("stroke-opacity", alpha(c)));
        }
        if self.no_outline {
            out.retain(|(k, _)| *k != "stroke-opacity");
            out.push(("stroke-opacity", 0.0.into()));
        }
        if let Some(w) = self.width {
            out.push(("stroke-width", w.into()));
        }
        if let Some(c) = self.fill {
            out.push(("fill", hex(c)));
            if !self.no_fill {
                out.push(("fill-opacity", alpha(c)));
            }
        }
        if self.no_fill {
            out.push(("fill-opacity", 0.0.into()));
        }
        if let Some(c) = self.icon {
            out.push(("marker-color", hex(c)));
        }
        out
    }
}

/// A document's shared styles, by `id`: `Style`s, and the normal half of each `StyleMap`.
struct Styles(HashMap<String, Style>);

impl Styles {
    fn of(doc: &str) -> Self {
        let mut styles = HashMap::new();
        let shared = |tag: &str, each: &mut dyn FnMut(String, &str)| {
            let close = format!("</{tag}>");
            let mut from = 0;
            while let Some((start, content)) = open_tag(doc, tag, from) {
                let Some(end) = doc[content..].find(&close).map(|j| content + j) else {
                    break;
                };
                if let Some(id) = attribute(doc, start, content, "id") {
                    each(id, &doc[content..end]);
                }
                from = end + close.len();
            }
        };
        shared("Style", &mut |id, body| {
            styles.insert(id, Style::read(body));
        });
        let mut maps = Vec::new();
        shared("StyleMap", &mut |id, body| {
            for pair in elements(body, "Pair") {
                if first_text(pair, "key").as_deref() == Some("normal") {
                    maps.push((id.clone(), Styles::named(&styles, pair)));
                }
            }
        });
        styles.extend(maps);
        Styles(styles)
    }

    /// The style `s` names with a `styleUrl` in this document, with any it holds itself on top.
    fn named(styles: &HashMap<String, Style>, s: &str) -> Style {
        let shared = first_text(s, "styleUrl")
            .and_then(|url| styles.get(url.strip_prefix('#')?).cloned())
            .unwrap_or_default();
        match elements(s, "Style").first() {
            Some(own) => shared.under(Style::read(own)),
            None => shared,
        }
    }

    fn of_placemark(&self, placemark: &str) -> Style {
        Self::named(&self.0, placemark)
    }
}

/// Every placemark shape in a KMZ archive: its main KML, and the KML files inside the same
/// archive that it links to with a `NetworkLink` (how GDAL's LIBKML and other writers lay out a
/// multi-layer KMZ: a `doc.kml` that only links `layers/*.kml`). A link is followed only to an
/// entry of this archive by a relative path; one to anywhere else (`http:`, an absolute path,
/// `..`) is not fetched. Linked files are followed two levels deep, 64 files at most, each read
/// once.
pub fn parse_kmz(bytes: &[u8]) -> anyhow::Result<Vec<GisFeature>> {
    parse_kmz_noted(bytes).map(|(features, _)| features)
}

/// [`parse_kmz`], with what the person should be told about anything left out, a link to a file
/// outside the archive or missing from it included.
pub fn parse_kmz_noted(bytes: &[u8]) -> anyhow::Result<(Vec<GisFeature>, Vec<String>)> {
    const MAX_DEPTH: usize = 2;
    const MAX_LINKED: usize = 64;
    let entries = crate::zip::entries(bytes)?;
    let root = main_kml(&entries)?;
    let mut out = Vec::new();
    let mut left = LeftOut::default();
    let mut budget = MAX_KMZ_BYTES;
    let mut seen: Vec<String> = vec![root.name.clone()];
    let mut queue: Vec<(String, usize)> = vec![(root.name.clone(), 0)];
    while let Some((name, depth)) = queue.pop() {
        let Some(entry) = entries.iter().find(|e| e.name == name) else {
            continue;
        };
        let raw = crate::zip::read(bytes, entry, MAX_KML_BYTES.min(budget))?;
        budget -= raw.len() as u64;
        let doc = clean(&text_of(raw));
        // A linked file that is not KML (an image, say) is skipped, not an error.
        if depth == 0 || doc.contains("<kml") || doc.contains("<Placemark") {
            // GDAL names a linked layer's file, not a folder in it.
            let file = name.rsplit('/').next().unwrap_or(&name);
            let layer = (depth > 0).then(|| file.rsplit_once('.').map_or(file, |(s, _)| s));
            out.extend(read_doc(&doc, layer, &mut left)?);
        }
        if depth >= MAX_DEPTH {
            continue;
        }
        let dir = name.rsplit_once('/').map_or("", |(d, _)| d);
        for link in elements(&doc, "NetworkLink") {
            let Some(href) = first_text(link, "href") else {
                continue;
            };
            let Some(target) = archive_path(dir, href.trim()) else {
                left.links.push(href.trim().to_string());
                continue;
            };
            if seen.contains(&target) {
                continue;
            }
            if !entries.iter().any(|e| e.name == target) {
                left.links.push(target);
                continue;
            }
            anyhow::ensure!(
                seen.len() <= MAX_LINKED,
                "the KMZ links more than {MAX_LINKED} KML files"
            );
            seen.push(target.clone());
            queue.push((target, depth + 1));
        }
    }
    Ok((out, left.notes()))
}

/// A `NetworkLink` href as a path inside the archive, relative to the linking file's directory;
/// `None` for anything that would leave the archive.
fn archive_path(dir: &str, href: &str) -> Option<String> {
    if href.is_empty() || href.contains("://") || href.starts_with('/') || href.contains('\\') {
        return None;
    }
    let mut parts: Vec<&str> = dir.split('/').filter(|p| !p.is_empty()).collect();
    for seg in href.split('/') {
        match seg {
            "" | "." => {}
            ".." => return None,
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

/// Is this file a zip archive (a KMZ), judging by its first bytes rather than its name?
pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

// ---- KML ---------------------------------------------------------------------------------------

/// The document with comments removed, CDATA unwrapped (its text escaped, so the tag scan
/// cannot mistake markup inside it for elements) and namespace prefixes dropped from tag names.
fn clean(kml: &str) -> String {
    let mut s = String::with_capacity(kml.len());
    let mut rest = kml;
    while let Some(i) = rest.find('<') {
        s.push_str(&rest[..i]);
        rest = &rest[i..];
        if let Some(body) = rest.strip_prefix("<!--") {
            rest = body.find("-->").map_or("", |j| &body[j + 3..]);
        } else if let Some(body) = rest.strip_prefix("<![CDATA[") {
            let end = body.find("]]>").unwrap_or(body.len());
            s.push_str(
                &body[..end]
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;"),
            );
            rest = body.get(end + 3..).unwrap_or("");
        } else {
            // A tag: copy it, minus any `prefix:` on its name.
            let end = rest.find('>').map_or(rest.len(), |j| j + 1);
            let tag = &rest[..end];
            let (open, name_start) = if tag.starts_with("</") {
                ("</", 2)
            } else {
                ("<", 1)
            };
            let body = &tag[name_start..];
            let name_end = body
                .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
                .unwrap_or(body.len());
            match body[..name_end].rfind(':') {
                Some(colon) if !body.starts_with('?') && !body.starts_with('!') => {
                    s.push_str(open);
                    s.push_str(&body[colon + 1..]);
                }
                _ => s.push_str(tag),
            }
            rest = &rest[end..];
        }
    }
    s.push_str(rest);
    s
}

/// Where the next `<name …>` element starts at or after `from`: the index of its `<`, and of the
/// first byte after its opening tag. A self-closing `<name/>` has no content, so it is skipped.
fn open_tag(s: &str, name: &str, mut from: usize) -> Option<(usize, usize)> {
    let pat = format!("<{name}");
    loop {
        let i = from + s.get(from..)?.find(&pat)?;
        let after = i + pat.len();
        let next = s[after..].chars().next()?;
        if next == '>' || next.is_whitespace() || next == '/' {
            let close = after + s[after..].find('>')?;
            if s[..close].ends_with('/') {
                from = close;
                continue;
            }
            return Some((i, close + 1));
        }
        from = after;
    }
}

/// The content of every `<name>` element in `s`, outermost first, in document order. Elements
/// of the same name nested in each other (a `Folder` in a `Folder`) are matched by depth.
fn elements<'a>(s: &'a str, name: &str) -> Vec<&'a str> {
    let close = format!("</{name}>");
    let mut out = Vec::new();
    let mut from = 0;
    while let Some((_, content)) = open_tag(s, name, from) {
        let mut depth = 1;
        let mut at = content;
        let end = loop {
            let next_close = s[at..].find(&close).map(|j| at + j);
            let next_open = open_tag(s, name, at).map(|(i, _)| i);
            match (next_open, next_close) {
                (Some(o), Some(c)) if o < c => {
                    depth += 1;
                    at = o + 1;
                }
                (_, Some(c)) => {
                    depth -= 1;
                    if depth == 0 {
                        break Some(c);
                    }
                    at = c + close.len();
                }
                (_, None) => break None,
            }
        };
        let Some(end) = end else { break };
        out.push(&s[content..end]);
        from = end + close.len();
    }
    out
}

/// The text of the first `<name>` element, entities decoded and trimmed; `None` when absent or
/// empty.
fn first_text(s: &str, name: &str) -> Option<String> {
    let text = decode(elements(s, name).first()?.trim());
    (!text.is_empty()).then_some(text)
}

/// The value of an attribute in the opening tag that ends just before `content_start`.
fn attribute(s: &str, tag_start: usize, content_start: usize, attr: &str) -> Option<String> {
    let tag = &s[tag_start..content_start];
    let pat = format!("{attr}=");
    let i = tag.find(&pat)? + pat.len();
    let quote = tag[i..].chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let body = &tag[i + 1..];
    Some(decode(&body[..body.find(quote)?]))
}

/// A placemark's `ExtendedData`: `<Data name="k"><value>v</value></Data>` and schema
/// `<SimpleData name="k">v</SimpleData>` alike.
/// `types` gives schema fields their types; a `Data` value has none and is text.
fn extended_data(
    placemark: &str,
    types: &HashMap<String, String>,
) -> Vec<(String, serde_json::Value)> {
    let mut out = Vec::new();
    for ed in elements(placemark, "ExtendedData") {
        for (tag, value_in) in [("Data", true), ("SimpleData", false)] {
            let close = format!("</{tag}>");
            let mut from = 0;
            while let Some((start, content)) = open_tag(ed, tag, from) {
                let Some(end) = ed[content..].find(&close).map(|j| content + j) else {
                    break;
                };
                if let Some(key) = attribute(ed, start, content, "name") {
                    let body = &ed[content..end];
                    let value = if value_in {
                        first_text(body, "value").unwrap_or_default().into()
                    } else {
                        typed(decode(body.trim()), types.get(&key).map(String::as_str))
                    };
                    out.push((key, value));
                }
                from = end + close.len();
            }
        }
    }
    out
}

/// The five predefined XML entities and numeric character references.
fn decode(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        let Some(semi) = rest.find(';').filter(|&j| j <= 10) else {
            out.push('&');
            rest = &rest[1..];
            continue;
        };
        let entity = &rest[1..semi];
        let ch = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16)
                .ok()
                .and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &rest[semi + 1..];
            }
            None => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A `<coordinates>` list: whitespace-separated `lon,lat[,alt]` tuples. A tuple that does not
/// read as a plausible longitude/latitude is dropped rather than drawn somewhere wrong, and
/// counted in `bad`.
fn coordinates(s: &str, bad: &mut usize) -> Vec<[f64; 2]> {
    let Some(text) = elements(s, "coordinates").into_iter().next() else {
        return Vec::new();
    };
    text.split_whitespace()
        .filter_map(|t| {
            let read = || {
                let mut it = t.split(',').map(|v| v.trim().parse::<f64>());
                let lon = it.next()?.ok()?;
                let lat = it.next()?.ok()?;
                ((-180.0..=180.0).contains(&lon) && (-90.0..=90.0).contains(&lat))
                    .then_some([lon, lat])
            };
            let p = read();
            *bad += usize::from(p.is_none());
            p
        })
        .collect()
}

/// Every shape in a placemark, in the order polygons, lines, points. A `Polygon`'s rings are
/// taken out of the text before lines are looked for, so a polygon boundary is not also read as
/// a line.
fn geometries(placemark: &str, bad: &mut usize) -> Vec<Geometry> {
    let mut out = Vec::new();
    let mut rest = placemark.to_string();
    for poly in elements(placemark, "Polygon") {
        let mut rings = Vec::new();
        for outer in elements(poly, "outerBoundaryIs") {
            rings.push(coordinates(outer, bad));
        }
        rings.truncate(1);
        for inner in elements(poly, "innerBoundaryIs") {
            for ring in elements(inner, "LinearRing") {
                rings.push(coordinates(ring, bad));
            }
        }
        if rings.first().is_some_and(|r| r.len() >= 3) {
            rings.retain(|r| r.len() >= 3);
            out.push(Geometry::Polygon(rings));
        }
        rest = rest.replacen(poly, "", 1);
    }
    for tag in ["LineString", "LinearRing"] {
        for line in elements(&rest, tag) {
            let pts = coordinates(line, bad);
            if pts.len() >= 2 {
                out.push(Geometry::LineString(pts));
            }
        }
    }
    for point in elements(&rest, "Point") {
        if let Some(&p) = coordinates(point, bad).first() {
            out.push(Geometry::Point(p));
        }
    }
    out
}

// ---- KMZ ---------------------------------------------------------------------------------------

/// The largest KML a KMZ may inflate to.
const MAX_KML_BYTES: u64 = 256 * 1024 * 1024;
/// The most a KMZ's KML files may inflate to together.
const MAX_KMZ_BYTES: u64 = 512 * 1024 * 1024;

/// The KML inside a KMZ: `doc.kml` at the top level if there is one, else the first `.kml`
/// entry, as KMZ readers do.
pub fn kml_of_kmz(zip: &[u8]) -> anyhow::Result<String> {
    let entries = crate::zip::entries(zip)?;
    let kml = main_kml(&entries)?;
    Ok(text_of(crate::zip::read(zip, kml, MAX_KML_BYTES)?))
}

/// The archive's main KML: `doc.kml`, else the first `.kml` entry.
fn main_kml(entries: &[crate::zip::Entry]) -> anyhow::Result<&crate::zip::Entry> {
    entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("doc.kml"))
        .or_else(|| {
            entries
                .iter()
                .find(|e| e.name.to_ascii_lowercase().ends_with(".kml"))
        })
        .ok_or_else(|| anyhow::anyhow!("the KMZ holds no .kml file"))
}

fn text_of(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|&b| b as char).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<kml xmlns="http://www.opengis.net/kml/2.2">
<Document>
  <name>Chase plan</name>
  <!-- a comment with <Placemark> inside must not count -->
  <Folder><name>Targets</name>
    <Folder>
      <Placemark>
        <name>Target &amp; staging</name>
        <description><![CDATA[Meet at <b>the gas station</b>]]></description>
        <ExtendedData>
          <Data name="priority"><value>1</value></Data>
          <SchemaData schemaUrl="#s"><SimpleData name="county">Grady</SimpleData></SchemaData>
        </ExtendedData>
        <Point><coordinates>-97.94,35.05,0</coordinates></Point>
      </Placemark>
    </Folder>
  </Folder>
  <Placemark>
    <name>Route</name>
    <LineString><tessellate>1</tessellate>
      <coordinates>
        -97.5,35.2,0 -97.6,35.3,0
        -97.7,35.4,0
      </coordinates>
    </LineString>
  </Placemark>
  <Placemark>
    <name>Area</name>
    <MultiGeometry>
      <Polygon>
        <outerBoundaryIs><LinearRing><coordinates>0,0 4,0 4,4 0,4 0,0</coordinates></LinearRing></outerBoundaryIs>
        <innerBoundaryIs><LinearRing><coordinates>1,1 2,1 2,2 1,1</coordinates></LinearRing></innerBoundaryIs>
      </Polygon>
      <Point><coordinates>2,2</coordinates></Point>
    </MultiGeometry>
  </Placemark>
  <Placemark><name>No shape</name></Placemark>
</Document>
</kml>"##;

    #[test]
    fn reads_every_placemark_shape_with_its_attributes() {
        let f = parse(DOC).unwrap();
        assert_eq!(f.len(), 4, "{f:#?}");
        assert_eq!(f[0].geometry, Geometry::Point([-97.94, 35.05]));
        assert_eq!(f[0].properties["name"], "Target & staging");
        assert_eq!(
            f[0].properties["description"],
            "Meet at <b>the gas station</b>"
        );
        assert_eq!(f[0].properties["priority"], "1");
        assert_eq!(f[0].properties["county"], "Grady");
        assert_eq!(
            f[1].geometry,
            Geometry::LineString(vec![[-97.5, 35.2], [-97.6, 35.3], [-97.7, 35.4]])
        );
        let Geometry::Polygon(rings) = &f[2].geometry else {
            panic!("{:?}", f[2].geometry)
        };
        assert_eq!(rings.len(), 2, "outer ring and one hole");
        assert_eq!(rings[1][0], [1.0, 1.0]);
        assert_eq!(f[3].geometry, Geometry::Point([2.0, 2.0]));
        assert_eq!(
            f[3].properties["name"], "Area",
            "a MultiGeometry's parts share it"
        );
    }

    #[test]
    fn namespace_prefixes_and_entities_are_handled() {
        let doc = r#"<kml:kml xmlns:kml="http://www.opengis.net/kml/2.2"><kml:Placemark>
            <kml:name>A &lt;b&gt; &#233;t&#xE9;</kml:name>
            <kml:Point><kml:coordinates>10,20</kml:coordinates></kml:Point>
            </kml:Placemark></kml:kml>"#;
        let f = parse(doc).unwrap();
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].properties["name"], "A <b> été");
        assert_eq!(f[0].geometry, Geometry::Point([10.0, 20.0]));
    }

    #[test]
    fn implausible_coordinates_and_non_kml_are_refused() {
        let doc = "<kml><Placemark><Point><coordinates>500000,4000000</coordinates></Point>\
                   </Placemark></kml>";
        assert!(parse(doc).unwrap().is_empty());
        assert!(parse("{\"type\": \"FeatureCollection\"}").is_err());
    }

    /// A one-entry zip archive, stored or deflated.
    fn zip_of(name: &str, body: &[u8], deflate: bool) -> Vec<u8> {
        use std::io::Write;
        let data = if deflate {
            let mut e =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            e.write_all(body).unwrap();
            e.finish().unwrap()
        } else {
            body.to_vec()
        };
        let method: u16 = if deflate { 8 } else { 0 };
        let mut z = Vec::new();
        z.extend_from_slice(b"PK\x03\x04");
        z.extend_from_slice(&[20, 0, 0, 0]);
        z.extend_from_slice(&method.to_le_bytes());
        z.extend_from_slice(&[0; 8]); // time, date, crc
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(body.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        z.extend_from_slice(name.as_bytes());
        z.extend_from_slice(&data);
        let cd = z.len();
        z.extend_from_slice(b"PK\x01\x02");
        z.extend_from_slice(&[20, 0, 20, 0, 0, 0]);
        z.extend_from_slice(&method.to_le_bytes());
        z.extend_from_slice(&[0; 8]);
        z.extend_from_slice(&(data.len() as u32).to_le_bytes());
        z.extend_from_slice(&(body.len() as u32).to_le_bytes());
        z.extend_from_slice(&(name.len() as u16).to_le_bytes());
        z.extend_from_slice(&[0; 12]); // extra, comment, disk, attrs
        z.extend_from_slice(&0u32.to_le_bytes()); // local header offset
        z.extend_from_slice(name.as_bytes());
        let cd_len = z.len() - cd;
        z.extend_from_slice(b"PK\x05\x06");
        z.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]);
        z.extend_from_slice(&(cd_len as u32).to_le_bytes());
        z.extend_from_slice(&(cd as u32).to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        z
    }

    /// A stored zip of several entries.
    fn zip_many(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut z, mut cd) = (Vec::new(), Vec::new());
        for (name, body) in files {
            let offset = z.len() as u32;
            let head = |sig: &[u8], central: bool| {
                let mut h = sig.to_vec();
                h.extend_from_slice(if central {
                    &[20, 0, 20, 0, 0, 0]
                } else {
                    &[20, 0, 0, 0]
                });
                h.extend_from_slice(&[0, 0]); // stored
                h.extend_from_slice(&[0; 8]);
                h.extend_from_slice(&(body.len() as u32).to_le_bytes());
                h.extend_from_slice(&(body.len() as u32).to_le_bytes());
                h.extend_from_slice(&(name.len() as u16).to_le_bytes());
                h
            };
            z.extend(head(b"PK\x03\x04", false));
            z.extend_from_slice(&[0, 0]);
            z.extend_from_slice(name.as_bytes());
            z.extend_from_slice(body);
            cd.extend(head(b"PK\x01\x02", true));
            cd.extend_from_slice(&[0; 12]);
            cd.extend_from_slice(&offset.to_le_bytes());
            cd.extend_from_slice(name.as_bytes());
        }
        let at = z.len();
        let n = files.len() as u16;
        z.extend_from_slice(&cd);
        z.extend_from_slice(b"PK\x05\x06");
        z.extend_from_slice(&[0, 0, 0, 0]);
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&n.to_le_bytes());
        z.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        z.extend_from_slice(&(at as u32).to_le_bytes());
        z.extend_from_slice(&[0, 0]);
        z
    }

    /// A multi-layer KMZ (GDAL's LIBKML layout): the main KML only links layer files inside the
    /// archive. Those are read; a link out of the archive, to the web or by an absolute path is
    /// not; a file linked twice is read once; links stop two levels down.
    #[test]
    fn a_kmz_reads_the_layers_its_main_kml_links_inside_the_archive_and_nothing_else() {
        let place = |n: &str, links: &[&str]| {
            let links: String = links
                .iter()
                .map(|h| format!("<NetworkLink><Link><href>{h}</href></Link></NetworkLink>"))
                .collect();
            format!(
                "<kml><Document>{links}<Placemark><name>{n}</name><Point><coordinates>-97,35</coordinates></Point></Placemark></Document></kml>"
            )
        };
        let doc = place(
            "root",
            &[
                "layers/a.kml",
                "layers/a.kml",
                "../evil.kml",
                "http://example.com/remote.kml",
                "/abs.kml",
            ],
        );
        let a = place("a", &["../doc.kml", "b.kml"]);
        let b = place("b", &["c.kml"]);
        let c = place("c", &[]);
        let evil = place("evil", &[]);
        let z = zip_many(&[
            ("doc.kml", doc.as_bytes()),
            ("layers/a.kml", a.as_bytes()),
            ("layers/b.kml", b.as_bytes()),
            ("layers/c.kml", c.as_bytes()),
            ("evil.kml", evil.as_bytes()),
            ("abs.kml", evil.as_bytes()),
        ]);
        let mut names: Vec<String> = parse_kmz(&z)
            .unwrap()
            .iter()
            .map(|f| f.properties["name"].as_str().unwrap().to_string())
            .collect();
        names.sort();
        assert_eq!(names, ["a", "b", "root"]);
        assert_eq!(archive_path("layers", "../x.kml"), None);
        assert_eq!(archive_path("", "https://x/y.kml"), None);
        assert_eq!(archive_path("", "/y.kml"), None);
        assert_eq!(
            archive_path("a/b", "./c/d.kml").as_deref(),
            Some("a/b/c/d.kml")
        );
    }

    #[test]
    fn a_kmz_is_unzipped_stored_or_deflated() {
        for deflate in [false, true] {
            let z = zip_of("doc.kml", DOC.as_bytes(), deflate);
            assert!(is_zip(&z));
            assert_eq!(parse_kmz(&z).unwrap().len(), 4, "deflate {deflate}");
        }
        let none = zip_of("icon.png", b"\x89PNG", false);
        assert!(parse_kmz(&none)
            .unwrap_err()
            .to_string()
            .contains("no .kml"));
    }

    #[test]
    fn a_damaged_kmz_is_an_error_never_a_panic() {
        let z = zip_of("doc.kml", DOC.as_bytes(), true);
        for cut in 0..z.len() {
            let _ = parse_kmz(&z[..cut]);
        }
        let mut flipped = z.clone();
        for i in 0..flipped.len() {
            flipped[i] ^= 0xFF;
            let _ = parse_kmz(&flipped);
            flipped[i] ^= 0xFF;
        }
    }

    /// Shared and inline styles, a style map, a typed schema, nested folders and a multi-part shape.
    const STYLED: &str = r##"<kml><Document>
      <Style id="red"><LineStyle><color>800000ff</color><width>2.5</width></LineStyle></Style>
      <StyleMap id="map">
        <Pair><key>highlight</key><styleUrl>#none</styleUrl></Pair>
        <Pair><key>normal</key><styleUrl>#red</styleUrl></Pair>
      </StyleMap>
      <Schema name="s" id="s"><SimpleField name="n" type="int"/>
        <SimpleField type="double" name="x"><displayName>X</displayName></SimpleField>
        <SimpleField name="t" type="string"/></Schema>
      <Folder><name>Outer</name>
        <Folder><name>Inner</name>
          <Placemark id="p1"><name>Two</name><styleUrl>#map</styleUrl>
            <ExtendedData><SchemaData schemaUrl="#s"><SimpleData name="n">007</SimpleData>
              <SimpleData name="x">1.5</SimpleData><SimpleData name="t">007</SimpleData></SchemaData></ExtendedData>
            <MultiGeometry><Point><coordinates>1,2</coordinates></Point>
              <Point><coordinates>3,4</coordinates></Point></MultiGeometry></Placemark>
        </Folder>
        <Placemark id="p2"><styleUrl>#red</styleUrl>
          <Style><LineStyle><color>ff00ff00</color></LineStyle><PolyStyle><fill>0</fill></PolyStyle></Style>
          <Point><coordinates>5,6</coordinates></Point></Placemark>
      </Folder></Document></kml>"##;

    #[test]
    fn ids_folders_types_styles_and_parts_survive() {
        let f = parse(STYLED).unwrap();
        assert_eq!(f.len(), 2, "{f:#?}");
        assert_eq!(
            f[0].geometry,
            Geometry::MultiPoint(vec![[1.0, 2.0], [3.0, 4.0]])
        );
        assert_eq!(f[0].id, Some("p1".into()));
        let p = &f[0].properties;
        assert_eq!(p["folder"], "Inner");
        assert_eq!(p["n"], 7);
        assert_eq!(p["x"], 1.5);
        assert_eq!(p["t"], "007", "a string field keeps its zeros");
        assert_eq!(p["stroke"], "#ff0000", "aabbggrr, through the style map");
        assert_eq!(p["stroke-opacity"], 0.502);
        assert_eq!(p["stroke-width"], 2.5);
        let p = &f[1].properties;
        assert_eq!(p["folder"], "Outer");
        assert_eq!(p["stroke"], "#00ff00", "its own style wins");
        assert_eq!(p["stroke-width"], 2.5, "over the shared one");
        assert_eq!(p["fill-opacity"], 0.0);
    }

    #[test]
    fn a_cut_off_document_is_an_error_and_lost_shapes_are_counted() {
        let cut = &STYLED[..STYLED.find("<Point><coordinates>5").unwrap()];
        let err = parse(cut).unwrap_err().to_string();
        assert!(err.contains("middle of a placemark"), "{err}");
        let doc = "<kml><Placemark><Point><coordinates>500000,4000000</coordinates></Point>\
                   </Placemark>";
        let (f, notes) = parse_noted(doc).unwrap();
        assert!(f.is_empty());
        assert_eq!(notes.len(), 3, "{notes:?}");
        assert!(
            notes[0].starts_with("1 placemark had no usable shape"),
            "{notes:?}"
        );
        assert!(notes[2].contains("</kml>"), "{notes:?}");
    }

    #[test]
    fn a_kmz_says_which_links_it_could_not_read() {
        let doc = b"<kml><NetworkLink><Link><href>layers/gone.kml</href></Link></NetworkLink>\
            <NetworkLink><Link><href>https://example.com/x.kml</href></Link></NetworkLink>\
            <NetworkLink><Link><href>layers/sirens.kml</href></Link></NetworkLink></kml>";
        let layer =
            b"<kml><Placemark><Point><coordinates>1,2</coordinates></Point></Placemark></kml>";
        let kmz = zip_many(&[("doc.kml", doc), ("layers/sirens.kml", layer)]);
        let (f, notes) = parse_kmz_noted(&kmz).unwrap();
        assert_eq!(
            f[0].properties["folder"], "sirens",
            "a linked layer is named by its file"
        );
        assert_eq!(
            notes,
            ["2 linked files not read: layers/gone.kml, https://example.com/x.kml"]
        );
    }
}
