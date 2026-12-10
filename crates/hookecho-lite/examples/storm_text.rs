//! Print an NST product's storm cells (or an NMD product's rotations) as the text the watch and the car parse:
//!
//!     cargo run -p hookecho-lite --example storm_text -- NST_FILE

fn main() {
    let path = std::env::args().nth(1).expect("usage: storm_text NST_FILE");
    let bytes = std::fs::read(path).expect("read");
    let d = hookecho_lite::storms::detections(&bytes).expect("not a Level 3 product");
    print!("{}", hookecho_lite::storms::encode(&d));
}
