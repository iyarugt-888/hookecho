//! What the app says around an experimental tornado marker: with a warning and no marker, with a
//! marker and no warning, from an old scan, and on an archived event. The marker is the real
//! one on a Moore volume, except that the alerts are given a copy with its tier raised.
use super::*;
use wxdata::tornado_id::Tier;

fn shot(rig: &mut Rig, name: &str) {
    for _ in 0..12 {
        rig.pass();
    }
    let side = SIZE.0.max(SIZE.1);
    let rgba = crate::headless::read_target(&rig.state.device, &rig.state.queue, &rig.target, side);
    let img = image::RgbaImage::from_raw(side, side, rgba).unwrap();
    image::imageops::crop_imm(&img, 0, 0, SIZE.0, SIZE.1)
        .to_image()
        .save(out_dir().join(format!("{name}.png")))
        .unwrap();
}

fn warning([lon, lat]: [f64; 2]) -> GeoFeature {
    let d = 0.4;
    GeoFeature {
        rings: vec![vec![
            [lon - d, lat - d],
            [lon + d, lat - d],
            [lon + d, lat + d],
            [lon - d, lat + d],
            [lon - d, lat - d],
        ]],
        fill: [200, 0, 0, 40],
        stroke: [255, 0, 0, 255],
        alert: Some(wxdata::overlay::AlertInfo {
            id: "t".into(),
            event: "Tornado Warning".into(),
            headline: String::new(),
            area: "Cleveland".into(),
            description: String::new(),
            instruction: String::new(),
            expires: Some(Utc::now() + chrono::Duration::minutes(30)),
            max_hail_in: None,
            max_wind: None,
            tornado_detection: None,
            damage_threat: None,
            source: None,
            ..Default::default()
        }),
        kind: wxdata::overlay::FeatureKind::Warning,
        title: "Tornado Warning".into(),
        detail: String::new(),
    }
}

#[test]
#[ignore = "GPU + HOOKECHO_MOORE_DIR"]
fn gpu_marker_disclosure() {
    let mut rig = Rig::new(false);
    rig.app.filters.show_tornado_id = true;
    let name = KTLX[5];
    rig.app.views[0].timeline.playhead = 5;
    rig.until("Moore's own verdict", 200, |r| {
        r.app
            .tornado_shown_for(name)
            .is_some_and(|(_, ids, l)| l.stand_in.is_none() && !ids.is_empty())
    });
    let (_, _, lineage) = rig.app.tornado_shown_for(name).unwrap().clone();

    // An archived event: the marker is there, and nothing alerted about it.
    assert!(rig.app.warning_banners.is_empty(), "an old scan alerted");
    assert_eq!(rig.app.tornado_alerted, None);
    let (rot, tds) = (
        rig.app.rot_shown_cache.peek(name).cloned().unwrap(),
        rig.app.tds_shown_cache.peek(name).cloned().unwrap(),
    );
    // Its warnings could not be fetched here: that is not told as there being none.
    let said = crate::marker_words::official(rig.app.warnings_beside_markers(), 0.0, 0.0);
    assert_eq!(said, ("Official warnings not loaded".into(), false));
    let mut circs = rig.app.cached_circulations(name, &rot, &tds);
    let at = [circs[0].id.lon, circs[0].id.lat];
    let v = &mut rig.app.views[0].camera;
    v.center = crate::render::mercator::lonlat_to_world(at[0] + 0.55, at[1]);
    shot(&mut rig, "marker-archived");
    let open = egui::Id::new(("circulation_open", 0usize));
    rig.ctx
        .data_mut(|d| d.insert_temp(open, Some((at[0], at[1]))));
    rig.pass();
    shot(&mut rig, "marker-card");

    // The same verdict on a scan made just now, then on one going stale. One scan read alone is
    // never more than Possible, which does not alert: this copy is raised to the tier that does.
    circs[0].id.tier = Tier::Likely;
    let scanned = |min: i64| {
        let mut l = lineage.clone();
        l.inputs = None;
        l.volume_time = Some(Utc::now() - chrono::Duration::minutes(min));
        l
    };
    let say = |rig: &mut Rig, min: i64| -> Option<(String, String)> {
        rig.app.tornado_alerted = None;
        rig.app.warning_banners.clear();
        rig.app.tornado_alert(0, &circs, Some(&scanned(min)));
        let b = rig.app.warning_banners.first()?;
        Some((b.0.clone(), b.1.clone()))
    };
    // A marker without a warning.
    rig.app.views[0].timeline.following = true;
    rig.app.alert_features = vec![warning([at[0] + 5.0, at[1]])];
    let (title, body) = say(&mut rig, 2).expect("a banner");
    assert!(title.starts_with("Experimental marker: "), "{title}");
    assert!(!title.contains("onfirmed"), "{title}");
    assert!(
        body.contains("No official tornado warning loaded here"),
        "{body}"
    );
    assert!(!body.contains("old scan"), "{body}");
    // A stale scan says so, and a past one says nothing.
    let (_, body) = say(&mut rig, 20).expect("a banner");
    assert!(body.contains("old scan"), "{body}");
    assert!(say(&mut rig, 40).is_none());
    // Under a warning, the official one is named; without a list, that is said.
    rig.app.alert_features = vec![warning(at)];
    let (_, body) = say(&mut rig, 2).expect("a banner");
    assert!(
        body.contains("OFFICIAL: Tornado Warning in effect here"),
        "{body}"
    );
    rig.app
        .banner("Tornado Warning".into(), "Cleveland, OK".into());
    shot(&mut rig, "marker-and-warning-banners");
    rig.app.alert_features[0].alert.as_mut().unwrap().expires =
        Some(Utc::now() - chrono::Duration::minutes(1));
    let (_, body) = say(&mut rig, 2).expect("a banner");
    assert!(!body.contains("in effect"), "an expired warning: {body}");
    rig.app.alert_features.clear();
    let (_, body) = say(&mut rig, 2).expect("a banner");
    assert!(body.contains("Official warnings not loaded"), "{body}");

    // A warning and no marker: nothing takes the warning's place, and nothing says all is clear.
    rig.app.alert_features = vec![warning(at)];
    rig.app.warning_banners.clear();
    rig.app.tornado_alerted = None;
    rig.app.tornado_alert(0, &[], Some(&scanned(2)));
    assert!(rig.app.warning_banners.is_empty());
    assert_eq!(rig.app.active_alert_features().len(), 1);
}
