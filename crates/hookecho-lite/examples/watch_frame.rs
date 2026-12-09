//! Render one Level 3 scan the way the watch map does, for off-device checks and screenshots:
//!
//!     cargo run -p hookecho-lite --example watch_frame -- SCAN OUT.rgba \
//!         RADAR_LAT RADAR_LON VIEW_LAT VIEW_LON WIDTH HEIGHT ZOOM [vel]
//!
//! Writes raw RGBA rows (WIDTH × HEIGHT × 4 bytes) and prints the strongest value in the frame.

use hookecho_lite::{Product, Raster, Reading};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 10 {
        eprintln!("usage: watch_frame SCAN OUT.rgba RLAT RLON LAT LON W H ZOOM [vel]");
        std::process::exit(2);
    }
    let f = |i: usize| a[i].parse::<f64>().expect("number");
    let (w, h) = (f(7) as usize, f(8) as usize);
    let mut r = Raster::new();
    if a.get(10).map(String::as_str) == Some("vel") {
        r.set_product(Product::Velocity);
    }
    let bytes = std::fs::read(&a[1]).expect("scan");
    assert!(r.add_frame(&bytes), "not a digital radial product");
    r.set_view(f(3), f(4), f(5), f(6), w, h, f(9));
    let mut best = f32::MIN;
    for y in 0..h {
        for x in 0..w {
            if let Reading::Value(v) = r.reading(0, x, y) {
                best = best.max(v);
            }
        }
    }
    std::fs::write(&a[2], r.render(0).expect("frame")).expect("write");
    println!("strongest {best}");
}
