use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;

use prism_core::{HdrFormat, HdrSource, VideoColorSpace};

pub(super) const TABLE: &str = "hdr-to-sdr.cube";
const GRID: usize = 33;

fn pq_nits(signal: f64) -> f64 {
    let powered = signal.powf(32.0 / 2523.0);
    let numerator = (powered - 3424.0 / 4096.0).max(0.0);
    let denominator = 2413.0 / 128.0 - 2392.0 / 128.0 * powered;
    10_000.0 * (numerator / denominator).powf(16384.0 / 2610.0)
}

fn hlg_scene_light(signal: f64) -> f64 {
    if signal <= 0.5 {
        signal * signal / 3.0
    } else {
        (((signal - 0.55991073) / 0.17883277).exp() + 0.28466892) / 12.0
    }
}

fn bt709_signal(light: f64) -> f64 {
    let light = light.clamp(0.0, 1.0);
    if light < 0.018 {
        4.5 * light
    } else {
        1.099 * light.powf(0.45) - 0.099
    }
}

fn map_to_sdr(source: HdrSource, [red, green, blue]: [f64; 3]) -> [f64; 3] {
    let (luma, rgb) = match source.primaries {
        VideoColorSpace::Bt2020 => (
            0.2627 * red + 0.6780 * green + 0.0593 * blue,
            [
                1.66049 * red - 0.58764 * green - 0.07285 * blue,
                -0.12455 * red + 1.13290 * green - 0.00835 * blue,
                -0.01815 * red - 0.10058 * green + 1.11873 * blue,
            ],
        ),
        VideoColorSpace::Bt709 => (
            0.2126 * red + 0.7152 * green + 0.0722 * blue,
            [red, green, blue],
        ),
    };
    let (gain, peak) = match source.format {
        HdrFormat::Hdr10 => (1.0, 10_000.0),
        HdrFormat::Hlg => (1000.0 * luma.powf(0.2), 1000.0),
    };
    let brightest = gain * rgb.into_iter().fold(0.0, f64::max);
    let reinhard = gain * (1.0 + 100.0 / peak) / (100.0 + brightest);
    rgb.map(|channel| bt709_signal(channel * reinhard))
}

fn write_table(source: HdrSource, path: &Path) -> io::Result<()> {
    let mut table = BufWriter::new(File::create_new(path)?);
    writeln!(table, "LUT_3D_SIZE {GRID}")?;
    let levels: [f64; GRID] = std::array::from_fn(|index| {
        let signal = index as f64 / (GRID - 1) as f64;
        match source.format {
            HdrFormat::Hdr10 => pq_nits(signal),
            HdrFormat::Hlg => hlg_scene_light(signal),
        }
    });
    for blue in levels {
        for green in levels {
            for red in levels {
                let [red, green, blue] = map_to_sdr(source, [red, green, blue]);
                writeln!(table, "{red:.5} {green:.5} {blue:.5}")?;
            }
        }
    }
    table.flush()
}

pub(super) async fn prepare(source: HdrSource, directory: &Path) -> io::Result<()> {
    let path = directory.join(TABLE);
    tokio::task::spawn_blocking(move || write_table(source, &path)).await?
}

pub(super) fn filters(source: HdrSource, resize: &str) -> String {
    let separator = if resize.is_empty() { "" } else { ":" };
    let matrix = match source.matrix {
        VideoColorSpace::Bt709 => "bt709",
        VideoColorSpace::Bt2020 => "bt2020",
    };
    format!(
        "scale={resize}{separator}in_color_matrix={matrix}:out_range=pc,format=rgb48le,\
         lut3d=file={TABLE}:interp=tetrahedral,\
         sidedata=delete:MASTERING_DISPLAY_METADATA,sidedata=delete:CONTENT_LIGHT_LEVEL,\
         sidedata=delete:DYNAMIC_HDR_PLUS,\
         setparams=color_trc=bt709:color_primaries=bt709,\
         scale=out_color_matrix=bt709:out_range=tv"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_white_and_black_follow_the_source_transfer() {
        assert!((pq_nits(0.50807842) - 100.0).abs() < 0.001);
        assert!((hlg_scene_light(0.75).powf(1.2) * 1000.0 - 203.0).abs() < 0.5);
        for format in [HdrFormat::Hdr10, HdrFormat::Hlg] {
            for primaries in [VideoColorSpace::Bt709, VideoColorSpace::Bt2020] {
                let source = HdrSource {
                    format,
                    primaries,
                    matrix: primaries,
                };
                assert_eq!(map_to_sdr(source, [0.0; 3]), [0.0; 3]);
                let peak = if format == HdrFormat::Hlg {
                    1.0
                } else {
                    10_000.0
                };
                for channel in map_to_sdr(source, [peak; 3]) {
                    assert!((channel - 1.0).abs() < 0.0001);
                }
            }
        }
    }
}
