//! How a two-model comparison is drawn and read out.

const COMPARE_OVERLAY_ALPHA: f32 = 0.5;

/// Apply the pane-local comparison blend without changing the user's ordinary layer-opacity
/// preference. The renderer owns a field-per-pane uniform, so this stays local even when another
/// pane shows B alone at full opacity.
pub(super) fn field_draw_opacity(
    layer: crate::render::FieldLayer,
    configured: f32,
    compare_overlay: bool,
) -> f32 {
    if compare_overlay && layer == crate::render::FieldLayer::CompareB {
        configured * COMPARE_OVERLAY_ALPHA
    } else {
        configured
    }
}

/// Human-readable form of one signed comparison sample for the selected display mode. Keeping
/// this shared between the linked probe and hover tooltip prevents a categorical mask from
/// claiming "disagree" in one surface and showing an unexplained number in the other.
pub(super) fn format_diff_readout(
    mode: crate::fielddiff::DiffMode,
    signed: f32,
    deadband: f32,
    units: &str,
) -> String {
    use crate::fielddiff::DiffMode;
    match mode {
        DiffMode::Signed => format!("{signed:+.1} {units}"),
        DiffMode::Absolute => format!("{:.1} {units}", signed.abs()),
        DiffMode::Percent => format!("{signed:+.0} % of B"),
        DiffMode::Disagreement => {
            let magnitude = signed.abs();
            let class = if magnitude <= deadband {
                "Agree"
            } else {
                "Disagree"
            };
            format!("{class} · Δ {magnitude:.1} {units}")
        }
    }
}
