use serde::{Deserialize, Serialize};

use super::project::{BwxProject, Tick};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CompatibilityReport {
    pub has_polymeter: bool,
    pub has_unaligned_bar_boundaries: bool,
    pub has_irrational_meter: bool,
    /// With per-track automation, the tracks disagree on the tempo; standard
    /// formats keep one tempo curve for the whole score.
    pub has_diverging_tempo: bool,
    /// The tracks disagree on repeat signs, or loops share a bar. Standard
    /// formats keep neither, so their files get the loops written out.
    pub unrolls_repeats: bool,
    pub standard_exports_enabled: bool,
    pub warning: Option<String>,
    /// What a standard export will do that the person should know about
    /// before choosing it; it does not stop the export.
    pub notice: Option<String>,
}

impl CompatibilityReport {
    pub fn analyze(project: &BwxProject, horizon_tick: Tick) -> Self {
        let mut boundaries_by_track = Vec::new();

        for track in &project.tracks {
            let mut cursor = 0;
            let mut boundaries = Vec::new();
            while cursor <= horizon_tick.max(1) {
                boundaries.push(cursor);
                let signature = track.signature_at(cursor);
                cursor += signature.measure_ticks().max(1);
            }
            boundaries_by_track.push(boundaries);
        }

        let has_unaligned_bar_boundaries = boundaries_by_track
            .windows(2)
            .any(|pair| pair[0] != pair[1]);

        let first_signature = project
            .tracks
            .first()
            .and_then(|track| track.time_signature_changes.first())
            .map(|change| change.signature);
        let has_polymeter = project.tracks.iter().any(|track| {
            track
                .time_signature_changes
                .first()
                .map(|change| change.signature)
                != first_signature
        });

        // Denominators past a 64th have no note value in the target formats.
        let has_irrational_meter = project.tracks.iter().any(|track| {
            track
                .time_signature_changes
                .iter()
                .any(|change| !change.signature.is_regular() || change.signature.denominator > 64)
        });

        let first = project.tracks.first();
        let has_diverging_tempo = project.per_track_automation
            && project.tracks.iter().skip(1).any(|track| {
                let first = first.expect("a second track implies a first");
                track.tempo_points != first.tempo_points
            });
        let unrolls_repeats = project.needs_unrolling_for_export();

        let incompatible = has_polymeter
            || has_unaligned_bar_boundaries
            || has_irrational_meter
            || has_diverging_tempo;
        let warning = if has_polymeter || has_unaligned_bar_boundaries {
            Some("Polyrhythms detected, incompatible format.".to_owned())
        } else if has_irrational_meter {
            Some("Irrational time signature, incompatible format.".to_owned())
        } else if has_diverging_tempo {
            Some("Tracks differ in tempo, incompatible format.".to_owned())
        } else {
            None
        };
        let notice = unrolls_repeats.then(|| {
            if project.has_diverging_repeats() {
                "Tracks have different repeats: TuxGuitar, Guitar Pro and MuseScore files get every track's loops unrolled (written out bar by bar).".to_owned()
            } else {
                "Loops that share a bar are unrolled (written out bar by bar) in TuxGuitar, Guitar Pro and MuseScore files.".to_owned()
            }
        });
        Self {
            has_polymeter,
            has_unaligned_bar_boundaries,
            has_irrational_meter,
            has_diverging_tempo,
            unrolls_repeats,
            standard_exports_enabled: !incompatible,
            warning,
            notice,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TICKS_PER_QUARTER;

    const BAR: Tick = TICKS_PER_QUARTER * 4;

    fn two_track_project() -> BwxProject {
        let mut project = BwxProject::demo();
        project.tracks.truncate(2);
        for track in &mut project.tracks {
            track.bar_marks.clear();
            track.tempo_points.clear();
            track.time_signature_changes = vec![super::super::project::TimeSignatureChange {
                at_tick: 0,
                signature: super::super::TimeSignature { numerator: 4, denominator: 4 },
            }];
        }
        project
    }

    fn analyze(project: &BwxProject) -> CompatibilityReport {
        CompatibilityReport::analyze(project, BAR * 8)
    }

    #[test]
    fn a_plain_project_has_nothing_to_report() {
        let report = analyze(&two_track_project());
        assert!(report.standard_exports_enabled);
        assert!(report.warning.is_none() && report.notice.is_none() && !report.unrolls_repeats);
    }

    #[test]
    fn tracks_that_repeat_differently_still_export_with_a_notice() {
        let mut project = two_track_project();
        project.tracks[0].set_repeat_open(0, true);
        project.tracks[0].set_repeat_close(BAR, 1);
        let report = analyze(&project);
        assert!(report.standard_exports_enabled && report.warning.is_none());
        assert!(report.unrolls_repeats);
        let notice = report.notice.unwrap();
        assert!(notice.contains("unrolled") && notice.contains("different repeats"), "{notice}");
    }

    #[test]
    fn loops_that_share_a_bar_get_their_own_notice() {
        let mut project = two_track_project();
        for track in &mut project.tracks {
            track.set_open_count(0, 2);
            track.set_closes(BAR, &[1, 1]);
        }
        let report = analyze(&project);
        assert!(report.standard_exports_enabled);
        assert!(report.notice.unwrap().contains("share a bar"));
    }

    #[test]
    fn a_tempo_that_differs_between_tracks_still_blocks_the_export() {
        let mut project = two_track_project();
        project.per_track_automation = true;
        project.tracks[0].tempo_points = vec![crate::core::TempoPoint::new(0, 100.0)];
        project.tracks[1].tempo_points = vec![crate::core::TempoPoint::new(0, 140.0)];
        let report = analyze(&project);
        assert!(!report.standard_exports_enabled);
        assert!(report.warning.unwrap().contains("tempo"));
    }
}
