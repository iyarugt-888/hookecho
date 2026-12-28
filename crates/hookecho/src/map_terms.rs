//! What each map provider lets an app do with its tiles. Looking at a map, saving an area of it
//! for use with no signal, and passing saved tiles on are three different permissions, and a
//! provider that is not known to give one is taken not to.
//!
//! Every download of an area goes through [`saved_source`] or [`Source::terms`]. Read 28 December
//! 2026 at the addresses given.

use crate::tiles::{BasemapStyle, Provider};

/// What a provider's terms allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Terms {
    pub provider: &'static str,
    /// Download an area ahead, for use with no signal.
    pub save: bool,
    /// Pass the saved tiles on to others.
    pub share: bool,
    /// Why it may not be saved, in words for the person.
    pub why: &'static str,
    /// Where that is written.
    pub page: &'static str,
}

impl Terms {
    const fn only_look(provider: &'static str, why: &'static str, page: &'static str) -> Self {
        Self {
            provider,
            save: false,
            share: false,
            why,
            page,
        }
    }
}

const OPEN_FREE_MAP: Terms = Terms {
    provider: "OpenFreeMap",
    save: true,
    share: true,
    why: "",
    page: "https://openfreemap.org/tos/",
};
/// Public elevation data on AWS, put there to be downloaded. Its credit goes with it.
const TERRAIN: Terms = Terms {
    provider: "Terrain Tiles",
    save: true,
    // Many sources with a line each. Saved areas are not exported, so this is not needed.
    share: false,
    why: "",
    page: "https://registry.opendata.aws/terrain-tiles/",
};

const ASK: &str = "its terms do not say that areas may be saved";
const FORBID: &str = "its terms forbid saving areas";

/// The terms of the map `style`.
pub fn of(style: BasemapStyle) -> Terms {
    use BasemapStyle as B;
    let only = Terms::only_look;
    match style.provider_kind() {
        Provider::Mapbox => {
            return only(
                "Mapbox",
                "it may be saved only with Mapbox's own software",
                "https://www.mapbox.com/legal/tos",
            )
        }
        Provider::MapTiler => {
            return only("MapTiler", FORBID, "https://www.maptiler.com/terms/cloud/")
        }
        Provider::Builtin => {}
    }
    if style.vector_palette().is_some() && !style.is_raster() {
        return OPEN_FREE_MAP;
    }
    match style {
        B::OsmStandard => only(
            "OpenStreetMap's own server",
            FORBID,
            "https://operations.osmfoundation.org/policies/tiles/",
        ),
        B::OpenTopoMap => only(
            "OpenTopoMap",
            "it asks apps not to download in bulk",
            "https://opentopomap.org/about",
        ),
        B::OsmHot | B::CyclOsm => only("OpenStreetMap France", ASK, "https://www.openstreetmap.fr/"),
        B::CartoPositron | B::CartoDarkMatter | B::CartoVoyager => {
            only("CARTO", ASK, "https://carto.com/basemaps")
        }
        B::Satellite | B::UsgsTopo | B::UsgsImageryTopo => only(
            "USGS The National Map",
            "the data is free, but its map server's rules do not say that areas may be saved",
            "https://www.usgs.gov/faqs/what-are-terms-uselicensing-map-services-and-data-national-map",
        ),
        B::CustomXyz => only("Your own tile source", "the app cannot know its terms", ""),
        _ if style.attribution().contains("Esri") => {
            only("Esri", ASK, "https://www.esri.com/en-us/legal/terms/full-master-agreement")
        }
        _ if style.timed() => only("This map", "it is a picture of one moment", ""),
        _ => only("This map", ASK, ""),
    }
}

/// What the app downloads areas from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Map,
    Terrain,
}

impl Source {
    pub fn terms(self) -> Terms {
        match self {
            Source::Map => OPEN_FREE_MAP,
            Source::Terrain => TERRAIN,
        }
    }
}

/// The source an area of `style` is saved from, or why there is none. Nothing is scheduled
/// without it.
pub fn saved_source(style: BasemapStyle) -> Result<Source, String> {
    let t = of(style);
    match t.save && t.provider == Source::Map.terms().provider {
        true => Ok(Source::Map),
        false => Err(format!("{}: {}", t.provider, t.why)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_vector_map_may_be_saved() {
        for s in BasemapStyle::ALL {
            let drawn = s.vector_palette().is_some() && !s.is_raster();
            assert_eq!(saved_source(s).is_ok(), drawn, "{s:?}");
            let t = of(s);
            assert!(t.save || (!t.why.is_empty() && !t.share), "{s:?}");
        }
        let osm = saved_source(BasemapStyle::OsmStandard).unwrap_err();
        assert!(osm.contains("forbid"), "{osm}");
        // A source of one's own is not known, whatever it is.
        assert!(saved_source(BasemapStyle::CustomXyz).is_err());
        assert!(Source::Terrain.terms().save);
    }
}
