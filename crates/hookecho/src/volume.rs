//! Where a radar volume comes from, per target.
//!
//! Native reads through the on-disk cache (any archived volume, kept indefinitely); the browser
//! reads through an offline chase pack in IndexedDB (`webcache.rs`) before touching the network,
//! which is what makes a saved loop play with no signal at all, then falls back to the same
//! module's automatic archive-volume cache for everything else archived. Every timeline fetch
//! goes through here so all three caches are one seam, not several call sites each.

pub use wxdata::level2::Wanted;
use wxdata::level2::{self, Identifier, Scan};

/// Runtime scan allocation identity without retaining its gate buffers. This is never a
/// persisted source identifier; equal volume names and local revisions can describe different
/// independently decoded scans in separate panes.
#[derive(Clone, Debug)]
pub(crate) struct ScanIdentity(std::sync::Weak<Scan>);

impl ScanIdentity {
    pub(crate) fn new(scan: &std::sync::Arc<Scan>) -> Self {
        Self(std::sync::Arc::downgrade(scan))
    }

    pub(crate) fn matches(&self, scan: &std::sync::Arc<Scan>) -> bool {
        self.0.as_ptr() == std::sync::Arc::as_ptr(scan)
    }
}

impl PartialEq for ScanIdentity {
    fn eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}
impl Eq for ScanIdentity {}
impl std::hash::Hash for ScanIdentity {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&(self.0.as_ptr() as usize), state);
    }
}

/// A volume's bytes, wherever they came from, not decoded yet. Getting this far can be given up
/// at any await; decoding it cannot be interrupted, so whoever loads ahead can decide in between
/// whether it is still worth doing.
pub enum Raw {
    /// From a file the user opened, which is read and decoded in one.
    Decoded(Box<Scan>),
    #[cfg(not(target_arch = "wasm32"))]
    File(Box<level2::VolumeFile>),
    #[cfg(target_arch = "wasm32")]
    Bytes {
        name: String,
        bytes: Vec<u8>,
        /// Fresh from the network, to keep once it has decoded.
        keep: bool,
    },
}

/// Read or download one volume, using whatever cache this target has.
///
/// `archived` is true for a volume this timeline already names — a published, immutable S3
/// object safe to keep — and false at the live head, where the newest object may still be
/// uploading and must always be re-read. `cache` is the native disk cache directory; native holds
/// this alongside `archived` for the same reason `download_scan` always has (a `None` cache_dir on
/// a filesystem-less test build should still behave, archived or not). The browser build has no
/// `cache_dir` at all, so `archived` is its own, and only, signal to try IndexedDB.
pub async fn read(
    id: Identifier,
    archived: bool,
    cache: Option<std::path::PathBuf>,
) -> anyhow::Result<Raw> {
    // A volume from a file the user opened is decoded from that file, never fetched.
    if let Some(local) = crate::open_volume::load(id.name()).await {
        return Ok(Raw::Decoded(Box::new(local?)));
    }
    #[cfg(target_arch = "wasm32")]
    {
        let _ = &cache;
        let name = id.name().to_string();
        let (bytes, keep) = if let Some(bytes) = crate::webcache::volume(&name).await {
            log::debug!("volume {name} came from an offline pack");
            (bytes, false)
        } else if !archived {
            (level2::volume_bytes(id).await?, false)
        } else if let Some(bytes) = crate::webcache::auto_cached_volume(&name).await {
            log::debug!("volume {name} came from the browser's automatic archive cache");
            (bytes, false)
        } else {
            (level2::volume_bytes(id).await?, true)
        };
        Ok(Raw::Bytes { name, bytes, keep })
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = archived;
        Ok(Raw::File(Box::new(level2::read_volume(id, cache).await?)))
    }
}

/// [`read`] for a volume the timeline names, telling `early` of the volume as far as it has come
/// once the picture `want`ed is whole in it. In a browser the whole volume always comes at once.
pub async fn read_early(
    id: Identifier,
    cache: Option<std::path::PathBuf>,
    want: Option<Wanted>,
    early: impl FnMut(Scan),
) -> anyhow::Result<Raw> {
    #[cfg(not(target_arch = "wasm32"))]
    if crate::open_volume::frame(id.name()).is_none() {
        return Ok(Raw::File(Box::new(
            level2::read_volume_early(id, cache, want, early).await?,
        )));
    }
    let _ = (want, early);
    read(id, true, cache).await
}

impl Raw {
    /// How long the file is, when that is known.
    pub fn bytes(&self) -> u64 {
        match self {
            Raw::Decoded(_) => 0,
            #[cfg(not(target_arch = "wasm32"))]
            Raw::File(file) => file.len(),
            #[cfg(target_arch = "wasm32")]
            Raw::Bytes { bytes, .. } => bytes.len() as u64,
        }
    }

    /// Whether it came over the network, rather than from this device.
    pub fn downloaded(&self) -> bool {
        match self {
            Raw::Decoded(_) => false,
            #[cfg(not(target_arch = "wasm32"))]
            Raw::File(file) => file.downloaded(),
            #[cfg(target_arch = "wasm32")]
            Raw::Bytes { keep, .. } => *keep,
        }
    }

    pub async fn decode(self) -> anyhow::Result<Scan> {
        match self {
            Raw::Decoded(scan) => Ok(*scan),
            #[cfg(not(target_arch = "wasm32"))]
            Raw::File(file) => file.decode().await,
            #[cfg(target_arch = "wasm32")]
            Raw::Bytes { name, bytes, keep } => {
                // Decode before caching, not after: `archived` means "this timeline already names
                // it," not "the radar has finished uploading it" — the trailing edge of the loop
                // window can still be mid-write, and a half-written object downloads as bytes that
                // fail to decode. Caching first would pin that broken download to IndexedDB
                // forever, since a cache hit is never re-checked against the network once it
                // exists.
                let kept = keep.then(|| bytes.clone());
                let scan = level2::scan_from_volume_bytes(&name, bytes).await?;
                if let Some(bytes) = kept {
                    crate::webcache::spawn_auto_cache_put(name, bytes);
                }
                Ok(scan)
            }
        }
    }
}

/// [`read`] and decode one volume.
pub async fn fetch(
    id: Identifier,
    archived: bool,
    cache: Option<std::path::PathBuf>,
) -> anyhow::Result<Scan> {
    read(id, archived, cache).await?.decode().await
}

/// A source of Level II data for one radar site: a live subscription plus a fallback poll for
/// the newest complete volume (ROADMAP_NEW.md Phase B1).
///
/// Formalizes what this app has always done — the Unidata/AWS chunk feed for live updates,
/// falling back to interval polling of the same bucket's archive/current objects — behind one
/// interface, so a second provider (a different aggregator, a user's own relay) could be added
/// without every caller learning a new shape, and so automatic failover (Phase B6) has something
/// to fail over between.
///
/// `dyn`-safe as of B6.1: the per-site arbiter needs to hold `Box<dyn Level2LiveProvider>` and
/// choose between providers at runtime — the exact moment this trait's own prior doc comment
/// named as the reason to add `#[async_trait]`'s boxing, rather than doing it up front on the
/// theory a second provider might someday exist (which this codebase's own engineering rules
/// warn against, section 2). Before this pass, nothing needed to pick a provider at runtime;
/// `UnidataLevel2Provider` was the only implementor and the only caller.
// `?Send` on wasm32: a browser tab has one thread for everything, and `reqwest`'s wasm transport
// holds `wasm_bindgen::Closure`s internally (not `Send`, since JS values never cross threads) —
// `async_trait`'s default expansion boxes the returned future as `dyn Future + Send`, which is
// simply the wrong bound on a target with no threads to send anything to. Native keeps the `Send`
// bound: every current call site already awaits this inside a `Send`-spawned task, and dropping
// the bound there would silently allow a future implementor to break that.
// Deliberately no `Send + Sync` supertrait bound here: a wasm32 provider may hold non-`Send` JS
// handles (see this cfg_attr's own doc comment on the macro invocation below), and a
// single-threaded target has no use for the bound anyway. A native call site that needs to move a
// boxed provider into a `Send` future adds `+ Send + Sync` at the point of use
// (`Box<dyn Level2LiveProvider + Send + Sync>`), same as any other trait object would.
#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
pub trait Level2LiveProvider {
    /// Stable label for source-health / diagnostics display.
    fn label(&self) -> &'static str;

    /// What this transport can and cannot do, independent of which provider it is — the per-site
    /// arbiter (B6.6) reasons about capabilities, not provider identity, so a third progressive
    /// source added later needs no arbiter changes. See
    /// [`wxdata::live_block::ProviderCapabilities`]'s own doc comment for what each field means.
    fn capabilities(&self) -> wxdata::live_block::ProviderCapabilities;

    /// Declared dependencies, never inferred from labels or capabilities. A relay may inspect
    /// optional metadata; failure to obtain it must not prevent data subscription.
    async fn inspect_topology(&self) -> wxdata::provider_topology::ProviderTopology {
        wxdata::provider_topology::ProviderTopology::default()
    }

    /// Stream live updates for `site`, starting from `base` — see [`wxdata::live::stream`] for
    /// the exact contract `active`/`on_update`/`on_progress` follow. Boxed rather than generic so
    /// the method itself stays a plain, nameable type across implementors.
    async fn subscribe(
        &self,
        site: String,
        base: std::sync::Arc<Scan>,
        active: Box<dyn Fn() -> bool + Send + Sync>,
        on_update: Box<dyn FnMut(wxdata::live::Update) + Send>,
        on_progress: Box<dyn FnMut(wxdata::live::ScanProgress) + Send>,
    ) -> anyhow::Result<()>;

    /// The provider's best current answer for `site`: unchanged from `current_name`, a new
    /// volume, or an error when nothing usable could be found.
    async fn latest_complete_volume(
        &self,
        site: &str,
        current_name: Option<&str>,
    ) -> anyhow::Result<LatestVolume>;
}

/// Outcome of [`Level2LiveProvider::latest_complete_volume`].
pub enum LatestVolume {
    /// Still `current_name` — nothing to redraw.
    UpToDate,
    New {
        name: String,
        time: chrono::DateTime<chrono::Utc>,
        scan: Scan,
    },
}

/// The provider this app has always used: Unidata's Level II chunk feed on AWS S3 for live
/// updates, falling back to the same organization's archive/current-object bucket.
pub struct UnidataLevel2Provider;

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl Level2LiveProvider for UnidataLevel2Provider {
    fn label(&self) -> &'static str {
        "Unidata Level II (AWS S3)"
    }

    async fn inspect_topology(&self) -> wxdata::provider_topology::ProviderTopology {
        wxdata::provider_topology::ProviderTopology::adapter(
            wxdata::provider_topology::UNIDATA_AWS_DOMAIN,
        )
    }

    fn capabilities(&self) -> wxdata::live_block::ProviderCapabilities {
        wxdata::live_block::ProviderCapabilities::unidata()
    }

    async fn subscribe(
        &self,
        site: String,
        base: std::sync::Arc<Scan>,
        active: Box<dyn Fn() -> bool + Send + Sync>,
        on_update: Box<dyn FnMut(wxdata::live::Update) + Send>,
        on_progress: Box<dyn FnMut(wxdata::live::ScanProgress) + Send>,
    ) -> anyhow::Result<()> {
        wxdata::live::stream(site, base, active, on_update, on_progress).await
    }

    async fn latest_complete_volume(
        &self,
        site: &str,
        current_name: Option<&str>,
    ) -> anyhow::Result<LatestVolume> {
        // Ask for two: the newest volume is usually still uploading, and one caught before its
        // metadata record lands can't be decoded at all. Falling back one volume shows
        // ~5-minute-old data instead of nothing.
        let mut ids = level2::latest_identifiers(site, 2).await?;
        let first = ids.remove(0);
        let prev = ids.pop();
        let name = first.name().to_string();
        if current_name == Some(name.as_str()) {
            return Ok(LatestVolume::UpToDate);
        }
        let time = first.date_time().unwrap_or_else(chrono::Utc::now);
        // No cache at the live head: the newest object can still be uploading, and a
        // half-written volume is not something to keep.
        match fetch(first, false, None).await {
            Ok(scan) => Ok(LatestVolume::New { name, time, scan }),
            Err(e) => match prev {
                // Only worth retrying when there IS an older volume and we're not already
                // showing it.
                Some(p) if current_name != Some(p.name()) => {
                    let pname = p.name().to_string();
                    let ptime = p.date_time().unwrap_or_else(chrono::Utc::now);
                    log::debug!("newest volume unusable ({e}); falling back to {pname}");
                    fetch(p, false, None)
                        .await
                        .map(|scan| LatestVolume::New {
                            name: pname,
                            time: ptime,
                            scan,
                        })
                        .map_err(|_| e)
                }
                _ => Err(e),
            },
        }
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn the_provider_names_itself() {
        assert_eq!(UnidataLevel2Provider.label(), "Unidata Level II (AWS S3)");
    }

    #[test]
    fn the_provider_advertises_its_own_capabilities() {
        let caps = UnidataLevel2Provider.capabilities();
        assert!(caps.progressive_radials);
        assert!(
            !caps.resume,
            "the chunk stream restarts, it does not resume by sequence"
        );
    }

    /// ROADMAP_NEW B6.1: the trait must actually be usable behind `dyn` — this is what "runtime-
    /// selectable" means. A regression here would not be a failing assertion so much as a compile
    /// error, but a compile-time property is still worth a named test: it documents *why* the
    /// trait has the shape it has, and it fails loudly (a compile error naming this test) if a
    /// future change to `subscribe`/`latest_complete_volume` accidentally reintroduces an
    /// object-safety violation.
    #[test]
    fn the_provider_is_usable_as_a_trait_object() {
        let boxed: Box<dyn Level2LiveProvider> = Box::new(UnidataLevel2Provider);
        assert_eq!(boxed.label(), "Unidata Level II (AWS S3)");
    }

    /// A real end-to-end exercise of the fallback logic against the live network: the first call
    /// must find a new volume from nothing, and an immediate second call naming what the first
    /// one just returned must come back `UpToDate` rather than re-downloading — the exact
    /// dedupe `spawn_fetch` relied on before this moved here. Can flake if the site happens to
    /// publish a new volume in between the two calls; that is a real event, not a false positive.
    #[tokio::test]
    #[ignore = "network"]
    async fn latest_complete_volume_finds_a_new_one_then_reports_up_to_date() {
        let provider = UnidataLevel2Provider;
        let name = match provider.latest_complete_volume("KTLX", None).await.unwrap() {
            LatestVolume::New { name, scan, .. } => {
                assert!(
                    scan.site().is_some(),
                    "a real volume decodes with site metadata"
                );
                name
            }
            LatestVolume::UpToDate => panic!("nothing to be up to date with on the first call"),
        };
        let again = provider
            .latest_complete_volume("KTLX", Some(&name))
            .await
            .unwrap();
        assert!(matches!(again, LatestVolume::UpToDate));
    }
}
