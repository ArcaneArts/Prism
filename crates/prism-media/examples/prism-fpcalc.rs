//! `fpcalc`-style CLI: prints the Chromaprint fingerprint Prism computes for an audio file as
//! JSON (`{"duration": secs, "fingerprint": "<compressed base64url>"}`). Used to seed the
//! offline AcoustID mock in the Phase 3 E2E and handy when debugging AcoustID matches.

fn main() {
    let Some(path) = std::env::args_os().nth(1) else {
        eprintln!("usage: prism-fpcalc <audio file>");
        std::process::exit(2);
    };
    match prism_media::chromaprint_file(std::path::Path::new(&path)) {
        Ok(fp) => println!(
            "{}",
            serde_json::json!({ "duration": fp.duration_secs, "fingerprint": fp.encoded })
        ),
        Err(e) => {
            eprintln!("prism-fpcalc: {e}");
            std::process::exit(1);
        }
    }
}
