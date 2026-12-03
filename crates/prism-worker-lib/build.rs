use std::path::Path;

fn main() {
    let dist_dir = Path::new("../../apps/web/dist");
    if !dist_dir.exists() {
        let _ = std::fs::create_dir_all(dist_dir);
    }
    println!("cargo:rerun-if-changed=../../apps/web/dist");
}
