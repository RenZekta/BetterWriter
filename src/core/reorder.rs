//! Rebuilding a project with its bars in another order, or repeated: what
//! export needs to write out loops a file format cannot hold, in one piece.

use super::{
    AutomationPoint, BwxProject, TempoPoint, Tick,
    bars::BarSpan,
    project::{BarMark, InstrumentTrack, TabNote, TimeSignatureChange},
    tuplets::TupletSpan,
};

/// One bar of a reordered project: the bar it copies and the repeat marks it
/// carries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BarPlace {
    pub source: usize,
    pub mark: BarMark,
}

/// The points of an automation lane that fall in the bars `places` copy,
/// moved along with them. A bar that has no point of its own at its start
/// takes the one in force there, so the lane reads the same in the copy.
fn moved_points<T: Copy>(
    points: &[T],
    at: impl Fn(&T) -> Tick,
    set: impl Fn(&mut T, Tick),
    spans: &[BarSpan],
    places: &[BarPlace],
    starts: &[Tick],
) -> Vec<T> {
    let mut sorted: Vec<T> = points.to_vec();
    sorted.sort_by_key(|point| at(point));
    let mut moved = Vec::new();
    for (place, &start) in places.iter().zip(starts) {
        let span = spans[place.source];
        if !sorted.iter().any(|point| at(point) == span.start)
            && let Some(before) = sorted.iter().rev().find(|point| at(point) < span.start)
        {
            let mut carried = *before;
            set(&mut carried, start);
            moved.push(carried);
        }
        for point in sorted.iter().filter(|point| (span.start..span.end).contains(&at(point))) {
            let mut copy = *point;
            set(&mut copy, start + (at(point) - span.start));
            moved.push(copy);
        }
    }
    moved
}

impl InstrumentTrack {
    /// A copy of the track whose bars are `places` one after another. Notes
    /// that run on across a barline stay joined only where the next bar
    /// placed is the next bar written. `None` when a place names a bar the
    /// track does not have.
    fn with_bars(&self, places: &[BarPlace]) -> Option<InstrumentTrack> {
        let spans = self.bar_spans();
        if places.iter().any(|place| place.source >= spans.len()) {
            return None;
        }
        let mut starts = Vec::with_capacity(places.len());
        let mut cursor = 0;
        for place in places {
            starts.push(cursor);
            cursor += spans[place.source].end - spans[place.source].start;
        }

        let mut track = self.clone();
        track.notes = Vec::new();
        track.tuplets = Vec::new();
        track.annotations = Vec::new();
        track.tremolo_bar = Vec::new();
        track.bar_marks = Vec::new();
        track.time_signature_changes = Vec::new();
        track.bar_count = places.len() as u32;
        let mut previous_signature = None;
        for (index, place) in places.iter().enumerate() {
            let span = spans[place.source];
            let shift = starts[index] - span.start;
            let follows_written = index > 0 && places[index - 1].source + 1 == place.source;
            let continues_written = places.get(index + 1).is_some_and(|next| next.source == place.source + 1);
            for note in self.notes.iter().filter(|note| (span.start..span.end).contains(&note.abs_tick)) {
                let mut copy: TabNote = note.clone();
                copy.id = track.notes.len() as u64 + 1;
                copy.abs_tick += shift;
                if note.end_tick() > span.end && !continues_written {
                    copy.duration_ticks = span.end - note.abs_tick;
                }
                if note.abs_tick == span.start && !follows_written {
                    copy.tied_from_previous = None;
                }
                track.notes.push(copy);
            }
            track.tuplets.extend(
                self.tuplets
                    .iter()
                    .filter(|tuplet| (span.start..span.end).contains(&tuplet.start))
                    .map(|tuplet| TupletSpan { start: tuplet.start + shift, ..*tuplet }),
            );
            track.annotations.extend(
                self.annotations
                    .iter()
                    .filter(|note| (span.start..span.end).contains(&note.tick))
                    .map(|note| super::annotations::TextAnnotation { tick: note.tick + shift, text: note.text.clone() }),
            );
            track.tremolo_bar.extend(
                self.tremolo_bar
                    .iter()
                    .filter(|dive| (span.start..span.end).contains(&dive.start))
                    .map(|dive| super::pitch::TremoloDive { start: dive.start + shift, ..dive.clone() }),
            );
            let signature = self.signature_at(span.start);
            if previous_signature != Some(signature) {
                track.time_signature_changes.push(TimeSignatureChange { at_tick: starts[index], signature });
                previous_signature = Some(signature);
            }
            if !place.mark.is_empty() {
                track.bar_marks.push(BarMark { at_tick: starts[index], ..place.mark });
            }
        }
        track.tempo_points =
            moved_points(&self.tempo_points, |p: &TempoPoint| p.at_tick, |p, tick| p.at_tick = tick, &spans, places, &starts);
        let automation = |points: &[AutomationPoint]| {
            moved_points(points, |p: &AutomationPoint| p.at_tick, |p, tick| p.at_tick = tick, &spans, places, &starts)
        };
        track.volume_points = automation(&self.volume_points);
        track.pan_points = automation(&self.pan_points);
        track.sort_notes();
        Some(track)
    }

    /// Whether any bar opens or closes more than one loop.
    pub fn has_stacked_loops(&self) -> bool {
        self.bar_marks.iter().any(|mark| mark.open_count() > 1 || mark.closes().len() > 1)
    }

    /// The bars of the track with every loop that shares a bar with another
    /// loop (opening or closing on the same bar) written out in playing
    /// order, and everything else as it is.
    pub fn bars_without_stacked_loops(&self) -> Vec<BarPlace> {
        let spans = self.bar_spans();
        let marks: Vec<BarMark> = spans.iter().map(|span| self.bar_mark_at(span.start)).collect();
        let regions = self.loop_regions();
        // A loop and the bars of its later endings are played as one piece.
        let mut extents: Vec<(usize, usize)> = regions
            .iter()
            .filter(|region| {
                regions
                    .iter()
                    .any(|other| other != *region && (other.start == region.start || other.close == region.close))
            })
            .map(|region| {
                let mut end = region.close;
                while marks.get(end + 1).is_some_and(|mark| mark.ending >= 2) {
                    end += 1;
                }
                (region.start, end)
            })
            .collect();
        extents.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for extent in extents {
            match merged.last_mut() {
                Some(last) if extent.0 <= last.1 => last.1 = last.1.max(extent.1),
                _ => merged.push(extent),
            }
        }

        let order: Vec<usize> = self.played_bars().iter().map(|played| played.bar).collect();
        let mut places = Vec::new();
        let mut bar = 0;
        while bar < spans.len() {
            if let Some(&(start, end)) = merged.iter().find(|extent| extent.0 == bar) {
                let first = order.iter().position(|&played| played == start).unwrap_or(0);
                places.extend(
                    order[first..]
                        .iter()
                        .take_while(|&&played| (start..=end).contains(&played))
                        .map(|&source| BarPlace { source, mark: BarMark::default() }),
                );
                bar = end + 1;
            } else {
                places.push(BarPlace { source: bar, mark: marks[bar] });
                bar += 1;
            }
        }
        places
    }
}

impl InstrumentTrack {
    /// The bars of the track in playing order, every repeat written out and
    /// no repeat sign left.
    fn bars_unrolled(&self) -> Vec<BarPlace> {
        self.played_bars()
            .iter()
            .map(|played| BarPlace { source: played.bar, mark: BarMark::default() })
            .collect()
    }

    /// The time signature of every bar and its length, which two tracks must
    /// agree on to share one bar grid.
    fn bar_signatures(&self) -> Vec<(super::TimeSignature, Tick)> {
        self.bar_spans().iter().map(|span| (self.signature_at(span.start), span.end - span.start)).collect()
    }
}

impl BwxProject {
    /// A copy of the project whose bars are `places` one after another, for
    /// every track and for the tempo curve. `None` when the tracks do not
    /// all have the same number of bars, or a place names a bar they lack.
    pub fn with_bars(&self, places: &[BarPlace]) -> Option<BwxProject> {
        let first = self.tracks.first()?;
        let bars = first.bar_count;
        if self.tracks.iter().any(|track| track.bar_count != bars) {
            return None;
        }
        let tracks = self.tracks.iter().map(|track| track.with_bars(places)).collect::<Option<Vec<_>>>()?;
        self.rebuilt(tracks, places)
    }

    /// The project with `tracks` in place of its own, and the shared tempo,
    /// volume and pan curves moved to follow the first track's `places`.
    fn rebuilt(&self, tracks: Vec<InstrumentTrack>, places: &[BarPlace]) -> Option<BwxProject> {
        let spans = self.tracks.first()?.bar_spans();
        let mut starts = Vec::with_capacity(places.len());
        let mut cursor = 0;
        for place in places {
            let span = spans.get(place.source)?;
            starts.push(cursor);
            cursor += span.end - span.start;
        }
        let mut project = self.clone();
        project.tracks = tracks;
        project.tempo_points =
            moved_points(&self.tempo_points, |p: &TempoPoint| p.at_tick, |p, tick| p.at_tick = tick, &spans, places, &starts);
        let automation = |points: &[AutomationPoint]| {
            moved_points(points, |p: &AutomationPoint| p.at_tick, |p, tick| p.at_tick = tick, &spans, places, &starts)
        };
        project.volume_points = automation(&self.volume_points);
        project.pan_points = automation(&self.pan_points);
        Some(project)
    }

    /// Whether the tracks disagree on their repeat signs.
    pub fn has_diverging_repeats(&self) -> bool {
        self.tracks
            .split_first()
            .is_some_and(|(first, rest)| rest.iter().any(|track| track.bar_marks != first.bar_marks))
    }

    /// Whether a score format has to be given the loops written out: they
    /// share a bar, or the tracks do not all repeat the same way.
    pub fn needs_unrolling_for_export(&self) -> bool {
        self.has_diverging_repeats() || self.tracks.first().is_some_and(InstrumentTrack::has_stacked_loops)
    }

    /// The project with its loops written out for the file formats that
    /// cannot hold them, or `None` when it needs nothing. When the tracks
    /// share their repeats only the loops that share a bar are written out;
    /// when they differ, every track is written out in its own playing order,
    /// the shorter ones padded with empty bars, since a score file has one
    /// grid of bars for all tracks. The tempo curve follows the first track.
    /// The error says why that cannot be done.
    pub fn unrolled_for_export(&self) -> Result<Option<BwxProject>, String> {
        let Some(first) = self.tracks.first() else {
            return Ok(None);
        };
        if !self.needs_unrolling_for_export() {
            return Ok(None);
        }
        if !self.has_diverging_repeats() {
            return self
                .with_bars(&first.bars_without_stacked_loops())
                .map(Some)
                .ok_or_else(|| "The tracks have different numbers of bars, so their loops cannot be unrolled.".to_owned());
        }
        let mut tracks = Vec::with_capacity(self.tracks.len());
        for track in &self.tracks {
            tracks.push(track.with_bars(&track.bars_unrolled()).ok_or_else(|| "A loop could not be unrolled.".to_owned())?);
        }
        let longest = tracks
            .iter()
            .max_by_key(|track| track.bar_count)
            .map(InstrumentTrack::bar_signatures)
            .unwrap_or_default();
        for track in &mut tracks {
            let own = track.bar_signatures();
            if own.iter().zip(&longest).any(|(a, b)| a != b) {
                return Err("The tracks repeat differently and their time signatures differ from bar to bar, so they cannot be unrolled into one grid of bars.".to_owned());
            }
            // Empty bars after the last one it plays, in the others' meter.
            let mut cursor: Tick = own.iter().map(|(_, length)| length).sum();
            let mut previous = own.last().map(|(signature, _)| *signature);
            for (signature, length) in &longest[own.len()..] {
                if previous != Some(*signature) {
                    track.time_signature_changes.push(TimeSignatureChange { at_tick: cursor, signature: *signature });
                    previous = Some(*signature);
                }
                cursor += length;
            }
            track.bar_count = longest.len() as u32;
        }
        self.rebuilt(tracks, &first.bars_unrolled())
            .map(Some)
            .ok_or_else(|| "A loop could not be unrolled.".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TICKS_PER_QUARTER;

    const BAR: Tick = TICKS_PER_QUARTER * 4;

    /// `count` bars with a note on fret `bar + 1` at the start of each.
    fn project_with_notes(count: u32) -> BwxProject {
        let mut project = BwxProject::demo();
        project.tracks.truncate(1);
        let track = &mut project.tracks[0];
        track.notes.clear();
        track.bar_marks.clear();
        track.tuplets.clear();
        track.annotations.clear();
        track.tremolo_bar.clear();
        track.tempo_points.clear();
        track.bar_count = count;
        let id = track.id;
        for bar in 0..count {
            project
                .insert_note(id, Tick::from(bar) * BAR, TICKS_PER_QUARTER, 0, bar as u8 + 1)
                .unwrap();
        }
        project
    }

    fn frets(track: &InstrumentTrack) -> Vec<(Tick, u8)> {
        let mut notes: Vec<_> = track.notes.iter().map(|note| (note.abs_tick, note.fret)).collect();
        notes.sort_unstable();
        notes
    }

    #[test]
    fn stacked_loops_are_written_out_in_playing_order() {
        let mut project = project_with_notes(3);
        let track = &mut project.tracks[0];
        track.set_open_count(0, 2);
        track.set_closes(BAR, &[1, 1]);
        let played = frets(&track.unrolled_for_playback().unwrap());
        let unrolled = project.unrolled_for_export().unwrap().unwrap();
        let track = &unrolled.tracks[0];
        assert_eq!(track.bar_count, 9);
        assert!(!track.has_repeats() && track.bar_marks.is_empty());
        assert_eq!(frets(track), played);
    }

    #[test]
    fn loops_that_do_not_stack_are_left_alone() {
        let mut project = project_with_notes(3);
        project.tracks[0].set_repeat_open(0, true);
        project.tracks[0].set_repeat_close(BAR, 1);
        assert!(project.unrolled_for_export().unwrap().is_none());
    }

    #[test]
    fn only_the_stacked_part_is_unrolled() {
        let mut project = project_with_notes(6);
        let track = &mut project.tracks[0];
        track.set_open_count(0, 2);
        track.set_closes(BAR, &[1, 1]);
        track.set_repeat_open(4 * BAR, true);
        track.set_repeat_close(5 * BAR, 2);
        let played = frets(&track.unrolled_for_playback().unwrap());
        let unrolled = project.unrolled_for_export().unwrap().unwrap();
        let track = &unrolled.tracks[0];
        // Bars 0-1 played four times, then 2 and 3, then the plain loop.
        assert_eq!(track.bar_count, 8 + 2 + 2);
        assert_eq!(track.bar_mark_at(10 * BAR).open_count(), 1);
        assert_eq!(track.bar_mark_at(11 * BAR).closes(), [2]);
        assert_eq!(track.bar_marks.len(), 2);
        assert_eq!(frets(&track.unrolled_for_playback().unwrap()), played);
    }

    #[test]
    fn stacked_loops_with_an_ending_are_unrolled_with_it() {
        let mut project = project_with_notes(4);
        let id = project.tracks[0].id;
        project.tracks[0].set_open_count(0, 2);
        project.tracks[0].set_closes(BAR * 2, &[1, 1]);
        project.add_alternate_ending(id, 2).unwrap();
        let played = frets(&project.tracks[0].unrolled_for_playback().unwrap());
        let unrolled = project.unrolled_for_export().unwrap().unwrap();
        assert!(!unrolled.tracks[0].has_repeats());
        assert_eq!(frets(&unrolled.tracks[0]), played);
    }

    #[test]
    fn the_tempo_curve_follows_the_copies() {
        let mut project = project_with_notes(3);
        project.tracks[0].set_open_count(0, 2);
        project.tracks[0].set_closes(BAR, &[1, 1]);
        project.tempo_points = vec![
            TempoPoint::new(0, 100.0),
            TempoPoint::new(BAR, 150.0),
        ];
        let unrolled = project.unrolled_for_export().unwrap().unwrap();
        // Bar 1 (150 bpm) is copied four times, and bar 2 after them carries
        // the tempo in force at its start; bar 0 (100 bpm) is copied four times.
        let at_bar_starts: Vec<f32> = unrolled
            .tempo_points
            .iter()
            .filter(|point| point.at_tick % BAR == 0)
            .map(|point| point.bpm)
            .collect();
        assert_eq!(at_bar_starts.iter().filter(|bpm| **bpm == 150.0).count(), 5);
        assert_eq!(at_bar_starts.iter().filter(|bpm| **bpm == 100.0).count(), 4);
        assert_eq!(unrolled.tempo_points.last().unwrap().bpm, 150.0);
    }

    /// Two tracks of `count` bars with a note on fret `bar + 1` in each.
    fn two_tracks(count: u32) -> BwxProject {
        let mut project = project_with_notes(count);
        let mut second = project.tracks[0].clone();
        second.id = project.tracks[0].id + 1;
        project.tracks.push(second);
        project
    }

    #[test]
    fn tracks_that_repeat_differently_are_each_written_out_and_padded() {
        let mut project = two_tracks(3);
        project.tracks[0].set_repeat_open(0, true);
        project.tracks[0].set_repeat_close(BAR, 1);
        assert!(project.has_diverging_repeats() && project.needs_unrolling_for_export());
        let unrolled = project.unrolled_for_export().unwrap().unwrap();
        // The first plays bars 0 1 0 1 2; the second plays 0 1 2 and rests.
        assert!(unrolled.tracks.iter().all(|track| track.bar_count == 5 && !track.has_repeats()));
        assert_eq!(frets(&unrolled.tracks[0]), [(0, 1), (BAR, 2), (2 * BAR, 1), (3 * BAR, 2), (4 * BAR, 3)]);
        assert_eq!(frets(&unrolled.tracks[1]), [(0, 1), (BAR, 2), (2 * BAR, 3)]);
    }

    #[test]
    fn a_track_with_loops_alone_is_unrolled_too() {
        let mut project = two_tracks(3);
        project.tracks[1].set_repeat_open(0, true);
        project.tracks[1].set_repeat_close(BAR, 1);
        let unrolled = project.unrolled_for_export().unwrap().unwrap();
        assert_eq!(unrolled.tracks[0].bar_count, 5);
        assert_eq!(frets(&unrolled.tracks[1]).len(), 5);
    }

    #[test]
    fn tracks_with_the_same_repeats_need_no_unrolling() {
        let mut project = two_tracks(3);
        for track in &mut project.tracks {
            track.set_repeat_open(0, true);
            track.set_repeat_close(BAR, 1);
        }
        assert!(!project.needs_unrolling_for_export());
        assert!(project.unrolled_for_export().unwrap().is_none());
    }

    #[test]
    fn differently_repeating_tracks_with_changing_meters_cannot_share_a_grid() {
        let mut project = two_tracks(4);
        for track in &mut project.tracks {
            track.time_signature_changes.push(TimeSignatureChange {
                at_tick: BAR,
                signature: super::super::TimeSignature { numerator: 3, denominator: 4 },
            });
        }
        project.tracks[0].set_repeat_open(0, true);
        project.tracks[0].set_repeat_close(0, 1);
        assert!(project.unrolled_for_export().is_err());
    }

    #[test]
    fn the_export_check_lets_diverging_repeats_through_with_a_notice() {
        let mut project = two_tracks(3);
        project.tracks[0].set_repeat_open(0, true);
        project.tracks[0].set_repeat_close(BAR, 1);
        let report = crate::core::CompatibilityReport::analyze(&project, 3 * BAR);
        assert!(report.standard_exports_enabled && report.warning.is_none());
        assert!(report.unrolls_repeats);
        assert!(report.notice.unwrap().contains("unrolled"));
        let plain = crate::core::CompatibilityReport::analyze(&two_tracks(3), 3 * BAR);
        assert!(plain.notice.is_none() && !plain.unrolls_repeats);
    }

    #[test]
    fn different_tempo_curves_still_block_a_standard_export() {
        let mut project = two_tracks(3);
        project.per_track_automation = true;
        project.tracks[0].tempo_points = vec![TempoPoint::new(0, 100.0)];
        project.tracks[1].tempo_points = vec![TempoPoint::new(0, 140.0)];
        let report = crate::core::CompatibilityReport::analyze(&project, 3 * BAR);
        assert!(!report.standard_exports_enabled);
        assert!(report.warning.unwrap().contains("tempo"));
    }

}
