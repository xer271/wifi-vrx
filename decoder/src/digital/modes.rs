//! Video modes: the PHY is the same in all; these sizes differ.

#[derive(Debug, PartialEq)]
pub struct Mode {
    pub name: &'static str,
    /// Training run to training run, average.
    pub frame_symbols: f32,
    /// Data symbols in a frame, specials included.
    pub ndata: usize,
    pub specials: usize,
    pub luma: usize,
    pub chroma: usize,
    pub cols: usize,
    pub rows: usize,
    pub wide: bool,
}

pub const MODES: [Mode; 4] = [
    Mode { name: "720p60", frame_symbols: 426.56, ndata: 409, specials: 3, luma: 22, chroma: 9, cols: 60, rows: 90, wide: true },
    Mode { name: "540p90", frame_symbols: 284.09, ndata: 245, specials: 4, luma: 23, chroma: 10, cols: 45, rows: 67, wide: true },
    Mode { name: "1080p30", frame_symbols: 852.26, ndata: 817, specials: 21, luma: 19, chroma: 8, cols: 90, rows: 135, wide: true },
    Mode { name: "960x720p60", frame_symbols: 426.13, ndata: 372, specials: 5, luma: 20, chroma: 8, cols: 60, rows: 90, wide: false },
];

/// The frame length decides, within 3 symbols; 720p60 and 960x720p60 share it, and their runs (12-14 against 52)
/// tell them apart. Without a length, the run alone.
pub fn detect(ntrain: usize, frame_symbols: Option<usize>) -> &'static Mode {
    if let Some(fs) = frame_symbols {
        let fits: Vec<&Mode> = MODES.iter().filter(|m| (m.frame_symbols - fs as f32).abs() < 3.0).collect();
        if fits.len() > 1 {
            return if ntrain <= 30 { &MODES[0] } else { &MODES[3] };
        }
        if let Some(&fit) = fits.first() {
            // a 720p60 run with a 1080p30 length: the next frame's run was missed
            if std::ptr::eq(fit, &MODES[2]) && ntrain <= 21 {
                return &MODES[0];
            }
            return fit;
        }
    }
    match ntrain {
        0..=21 => &MODES[0],
        22..=32 => &MODES[2],
        33..=40 => &MODES[1],
        _ => &MODES[3],
    }
}
