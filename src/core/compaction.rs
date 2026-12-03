//! Rolling stretches of bars that repeat exactly into loops. Files written
//! for older formats, or without loops, spell a repeated section out bar by
//! bar; this finds them again. Two bars count as the same only when nothing
//! at all tells them apart: the notes and everything on them, the texts, the
//! tuplets, the tremolo bar, the automation and the time signature, on every
//! track.

use super::{
    AutomationPoint, BwxProject, TempoPoint, TempoTransition, Tick,
    bars::{BarSpan, MAX_REPEAT_COUNT},
    pitch::TremoloDive,
    project::{InstrumentTrack, MAX_STACKED_REPEATS, TabNote, TimeSignature},
    tuplets::TupletSpan,
};

/// What `compact_repeats` did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CompactStats {
    pub loops: usize,
    pub bars_removed: usize,
}

/// Everything about one bar of one track, with times counted from its start.
#[derive(Clone, Debug, PartialEq)]
struct TrackBar {
    signature: TimeSignature,
    length: Tick,
    /// Notes that sound into the bar from an earlier one.
    carried_in: Vec<TabNote>,
    notes: Vec<TabNote>,
    tuplets: Vec<TupletSpan>,
    annotations: Vec<(Tick, String)>,
    dives: Vec<TremoloDive>,
    tempo: Vec<TempoPoint>,
    volume: Vec<AutomationPoint>,
    pan: Vec<AutomationPoint>,
    state: LaneState,
}

/// One bar of the whole project: every track's, and the shared curves.
#[derive(Clone, Debug, PartialEq)]
struct BarKey {
    tracks: Vec<TrackBar>,
    tempo: Vec<TempoPoint>,
    volume: Vec<AutomationPoint>,
    pan: Vec<AutomationPoint>,
    state: LaneState,
}

/// What the tempo, volume and pan lanes are doing as a bar starts: the
/// point in force there, and how far into a gradual change it is.
#[derive(Clone, Debug, PartialEq)]
struct LaneState {
    tempo: Option<TempoPoint>,
    volume: Option<AutomationPoint>,
    pan: Option<AutomationPoint>,
    ramps: [Option<Tick>; 3],
}

fn lane_state(tempo: &[TempoPoint], volume: &[AutomationPoint], pan: &[AutomationPoint], span: BarSpan) -> LaneState {
    let progressive = |transition: TempoTransition| transition == TempoTransition::Progressive;
    // The point in force, with where it sits and whether it shows a label
    // left out: only what it sets counts.
    let governing = |points: &[AutomationPoint]| {
        points
            .iter()
            .filter(|point| point.at_tick <= span.start)
            .max_by_key(|point| point.at_tick)
            .map(|point| AutomationPoint { at_tick: 0, hidden: false, ..*point })
    };
    LaneState {
        tempo: tempo
            .iter()
            .filter(|point| point.at_tick <= span.start)
            .max_by_key(|point| point.at_tick)
            .map(|point| TempoPoint { at_tick: 0, hidden: false, ..*point }),
        volume: governing(volume),
        pan: governing(pan),
        ramps: [
            ramp_offset(tempo, |p| p.at_tick, |p| progressive(p.transition), span),
            ramp_offset(volume, |p| p.at_tick, |p| progressive(p.transition), span),
            ramp_offset(pan, |p| p.at_tick, |p| progressive(p.transition), span),
        ],
    }
}

/// The points that fall in the bar, with times counted from its start. The
/// mark that opens the song at tick 0 is left out: it sets the starting
/// value, which `LaneState` compares, and every repeated copy of the first
/// bars simply carries on from it.
fn relative<T: Copy>(points: &[T], at: impl Fn(&T) -> Tick, set: impl Fn(&mut T, Tick), span: BarSpan) -> Vec<T> {
    let mut inside: Vec<T> = points
        .iter()
        .filter(|point| (span.start..span.end).contains(&at(point)) && at(point) != 0)
        .copied()
        .collect();
    inside.sort_by_key(|point| at(point));
    for point in &mut inside {
        let tick = at(point) - span.start;
        set(point, tick);
    }
    inside
}

/// How far into a gradual change of an automation lane the bar starts, if
/// one is under way: bars inside the same ramp sound different even when no
/// point falls in them.
fn ramp_offset<T>(points: &[T], at: impl Fn(&T) -> Tick, progressive: impl Fn(&T) -> bool, span: BarSpan) -> Option<Tick> {
    let governing = points.iter().filter(|point| at(point) <= span.start).max_by_key(|point| at(point))?;
    (progressive(governing) && points.iter().any(|point| at(point) > at(governing)))
        .then(|| span.start - at(governing))
}

fn track_bar(track: &InstrumentTrack, span: BarSpan) -> TrackBar {
    let normalized = |note: &TabNote| {
        let mut copy = note.clone();
        copy.id = 0;
        copy.abs_tick -= span.start;
        copy
    };
    let mut notes: Vec<TabNote> = track
        .notes
        .iter()
        .filter(|note| (span.start..span.end).contains(&note.abs_tick))
        .map(normalized)
        .collect();
    notes.sort_by_key(|note| (note.abs_tick, note.string_index, note.fret));
    let mut carried_in: Vec<TabNote> = track
        .notes
        .iter()
        .filter(|note| note.abs_tick < span.start && note.end_tick() > span.start)
        .map(normalized)
        .collect();
    carried_in.sort_by_key(|note| (note.abs_tick, note.string_index, note.fret));
    let mut annotations: Vec<(Tick, String)> = track
        .annotations
        .iter()
        .filter(|note| (span.start..span.end).contains(&note.tick))
        .map(|note| (note.tick - span.start, note.text.clone()))
        .collect();
    annotations.sort();
    let mut dives: Vec<TremoloDive> = track
        .tremolo_bar
        .iter()
        .filter(|dive| (span.start..span.end).contains(&dive.start))
        .map(|dive| TremoloDive { start: dive.start - span.start, ..dive.clone() })
        .collect();
    dives.sort_by_key(|dive| dive.start);
    let mut tuplets: Vec<TupletSpan> = track
        .tuplets
        .iter()
        .filter(|tuplet| (span.start..span.end).contains(&tuplet.start))
        .map(|tuplet| TupletSpan { start: tuplet.start - span.start, ..*tuplet })
        .collect();
    tuplets.sort_by_key(|tuplet| tuplet.start);
    TrackBar {
        signature: track.signature_at(span.start),
        length: span.end - span.start,
        carried_in,
        notes,
        tuplets,
        annotations,
        dives,
        tempo: relative(&track.tempo_points, |p: &TempoPoint| p.at_tick, |p, t| p.at_tick = t, span),
        volume: relative(&track.volume_points, |p: &AutomationPoint| p.at_tick, |p, t| p.at_tick = t, span),
        pan: relative(&track.pan_points, |p: &AutomationPoint| p.at_tick, |p, t| p.at_tick = t, span),
        state: lane_state(&track.tempo_points, &track.volume_points, &track.pan_points, span),
    }
}

enum Item {
    Bar(usize),
    Loop { body: Vec<Item>, plays: u16 },
}

/// What the search needs to know about each bar.
struct Bars {
    /// Which bars are the same as which; `None` for a bar that must stay
    /// where it is.
    class: Vec<Option<usize>>,
    has_notes: Vec<bool>,
    /// A note starting with the bar is tied to the one before it.
    tied_start: Vec<bool>,
    /// A note sounds on past the end of the bar.
    runs_past_end: Vec<bool>,
}

impl Bars {
    /// Whether `length` bars from `from` may become the body of a loop: they
    /// must be free to move, hold some notes, and neither tie nor sound on
    /// across the loop's edges, which would change when the loop turns back.
    fn can_loop(&self, from: usize, length: usize) -> bool {
        let body = from..from + length;
        self.class[body.clone()].iter().all(Option::is_some)
            && self.has_notes[body].iter().any(|&notes| notes)
            && !self.tied_start[from]
            && !self.runs_past_end[from + length - 1]
    }

    fn same_as_before(&self, from: usize, length: usize, copy: usize) -> bool {
        (0..length).all(|offset| self.class[from + offset] == self.class[from + copy * length + offset])
    }

    /// The loop that saves the most bars from `from` within `to`: its body
    /// length and how many times the body appears. Shorter bodies win ties.
    fn best_loop(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        let mut best: Option<(usize, usize)> = None;
        for length in 1..=(to - from) / 2 {
            if !self.can_loop(from, length) {
                continue;
            }
            let mut copies = 1;
            while copies <= usize::from(MAX_REPEAT_COUNT)
                && from + (copies + 1) * length <= to
                && self.same_as_before(from, length, copies)
            {
                copies += 1;
            }
            if copies >= 2 && best.is_none_or(|(l, c)| length * (copies - 1) > l * (c - 1)) {
                best = Some((length, copies));
            }
        }
        best
    }

    /// Splits `from..to` into bars and loops, loops inside loops included.
    fn plan(&self, from: usize, to: usize, depth: usize) -> Vec<Item> {
        let mut items = Vec::new();
        let mut at = from;
        while at < to {
            match self.best_loop(from.max(at), to).filter(|_| depth < MAX_STACKED_REPEATS) {
                Some((length, copies)) => {
                    items.push(Item::Loop {
                        body: self.plan(at, at + length, depth + 1),
                        plays: (copies - 1) as u16,
                    });
                    at += length * copies;
                }
                None => {
                    items.push(Item::Bar(at));
                    at += 1;
                }
            }
        }
        items
    }
}

/// The bars kept, in order, with the loops opening and closing on each
/// (by position among the kept bars).
fn emit(
    items: &[Item],
    kept: &mut Vec<usize>,
    opens: &mut std::collections::BTreeMap<usize, u8>,
    closes: &mut std::collections::BTreeMap<usize, Vec<u16>>,
    loops: &mut usize,
) {
    for item in items {
        match item {
            Item::Bar(bar) => kept.push(*bar),
            Item::Loop { body, plays } => {
                let first = kept.len();
                emit(body, kept, opens, closes, loops);
                *opens.entry(first).or_default() += 1;
                closes.entry(kept.len() - 1).or_default().push(*plays);
                *loops += 1;
            }
        }
    }
}

fn drop_span<T>(points: &mut Vec<T>, at: impl Fn(&T) -> Tick, set: impl Fn(&mut T, Tick), span: BarSpan) {
    points.retain(|point| !(span.start..span.end).contains(&at(point)));
    for point in points.iter_mut() {
        if at(point) >= span.end {
            let tick = at(point) - (span.end - span.start);
            set(point, tick);
        }
    }
}

impl BwxProject {
    /// Rolls every stretch of bars that repeats exactly into a loop, loops
    /// inside loops where a repeated stretch itself repeats a bar. Bars that
    /// already carry a repeat sign or an ending stay as they are, and so does
    /// everything before the last close of a file whose loops open nowhere.
    /// Playback stays the same.
    pub fn compact_repeats(&mut self) -> CompactStats {
        let Some(first) = self.tracks.first() else {
            return CompactStats::default();
        };
        let bars = first.bar_count as usize;
        if bars < 2 || self.tracks.iter().any(|track| track.bar_count as usize != bars) {
            return CompactStats::default();
        }
        let all_spans: Vec<Vec<BarSpan>> = self.tracks.iter().map(InstrumentTrack::bar_spans).collect();
        let spans = &all_spans[0];

        // A close with no open before it loops back to the start (or the
        // previous close), which a new loop would change: leave those alone.
        let opens: usize = first.bar_marks.iter().map(|mark| usize::from(mark.open_count())).sum();
        let closes: usize = first.bar_marks.iter().map(|mark| mark.closes().len()).sum();
        let frozen_until = if opens < closes {
            first.bar_marks.iter().filter(|mark| mark.repeat_close > 0).map(|mark| first.bar_index_at(mark.at_tick) as usize + 1).max().unwrap_or(0)
        } else {
            0
        };

        let mut keys: Vec<BarKey> = Vec::new();
        let mut class = Vec::with_capacity(bars);
        let mut has_notes = Vec::with_capacity(bars);
        let mut tied_start = Vec::with_capacity(bars);
        let mut runs_past_end = Vec::with_capacity(bars);
        for bar in 0..bars {
            let span = spans[bar];
            let marked = self
                .tracks
                .iter()
                .zip(&all_spans)
                .any(|(track, track_spans)| !track.bar_mark_at(track_spans[bar].start).is_empty());
            has_notes.push(self.tracks.iter().any(|track| track.notes.iter().any(|n| (span.start..span.end).contains(&n.abs_tick))));
            tied_start.push(
                self.tracks
                    .iter()
                    .any(|track| track.notes.iter().any(|n| n.abs_tick == span.start && n.tied_from_previous.is_some())),
            );
            runs_past_end.push(
                self.tracks
                    .iter()
                    .any(|track| track.notes.iter().any(|n| n.abs_tick < span.end && n.end_tick() > span.end)),
            );
            if marked || bar < frozen_until {
                class.push(None);
                continue;
            }
            let key = BarKey {
                tracks: self
                    .tracks
                    .iter()
                    .zip(&all_spans)
                    .map(|(track, track_spans)| track_bar(track, track_spans[bar]))
                    .collect(),
                tempo: relative(&self.tempo_points, |p: &TempoPoint| p.at_tick, |p, t| p.at_tick = t, span),
                volume: relative(&self.volume_points, |p: &AutomationPoint| p.at_tick, |p, t| p.at_tick = t, span),
                pan: relative(&self.pan_points, |p: &AutomationPoint| p.at_tick, |p, t| p.at_tick = t, span),
                state: lane_state(&self.tempo_points, &self.volume_points, &self.pan_points, span),
            };
            let id = keys.iter().position(|known| *known == key).unwrap_or_else(|| {
                keys.push(key);
                keys.len() - 1
            });
            class.push(Some(id));
        }

        let search = Bars { class, has_notes, tied_start, runs_past_end };
        let plan = search.plan(0, bars, 0);
        let mut kept = Vec::new();
        let (mut open_at, mut close_at) = (Default::default(), Default::default());
        let mut loops = 0;
        emit(&plan, &mut kept, &mut open_at, &mut close_at, &mut loops);
        if kept.len() == bars {
            return CompactStats::default();
        }

        // Take the repeated copies out, last first so earlier bars stay put.
        let removed: Vec<usize> = (0..bars).filter(|bar| !kept.contains(bar)).rev().collect();
        let ids: Vec<u64> = self.tracks.iter().map(|track| track.id).collect();
        for &bar in &removed {
            for (track_index, id) in ids.iter().enumerate() {
                let span = all_spans[track_index][bar];
                self.delete_bar(*id, span.start);
                let track = self.track_mut(*id).expect("the track is still there");
                drop_span(&mut track.tempo_points, |p| p.at_tick, |p, t| p.at_tick = t, span);
                drop_span(&mut track.volume_points, |p| p.at_tick, |p, t| p.at_tick = t, span);
                drop_span(&mut track.pan_points, |p| p.at_tick, |p, t| p.at_tick = t, span);
            }
            let span = spans[bar];
            drop_span(&mut self.tempo_points, |p| p.at_tick, |p, t| p.at_tick = t, span);
            drop_span(&mut self.volume_points, |p| p.at_tick, |p, t| p.at_tick = t, span);
            drop_span(&mut self.pan_points, |p| p.at_tick, |p, t| p.at_tick = t, span);
        }
        for id in ids {
            let track = self.track_mut(id).expect("the track is still there");
            let now = track.bar_spans();
            for (&position, &count) in &open_at {
                let start = now[position].start;
                let existing = track.bar_mark_at(start).open_count();
                track.set_open_count(start, existing + count);
            }
            for (&position, plays) in &close_at {
                let start = now[position].start;
                let mut all = track.bar_mark_at(start).closes();
                all.extend(plays);
                track.set_closes(start, &all);
            }
        }
        CompactStats { loops, bars_removed: removed.len() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::TICKS_PER_QUARTER;

    const BAR: Tick = TICKS_PER_QUARTER * 4;

    /// One bar per letter of `pattern`, with a quarter note on the fret the
    /// letter stands for (`.` is an empty bar).
    fn project_of(pattern: &str) -> BwxProject {
        let mut project = BwxProject::demo();
        project.tracks.truncate(1);
        let track = &mut project.tracks[0];
        track.notes.clear();
        track.bar_marks.clear();
        track.tuplets.clear();
        track.annotations.clear();
        track.tremolo_bar.clear();
        track.tempo_points.clear();
        track.bar_count = pattern.len() as u32;
        let id = track.id;
        for (bar, letter) in pattern.chars().enumerate() {
            if letter != '.' {
                let fret = letter as u8 - b'A' + 1;
                project.insert_note(id, bar as Tick * BAR, TICKS_PER_QUARTER, 0, fret).unwrap();
            }
        }
        project
    }

    /// What plays, in order: the fret of every note with its start.
    fn playing(project: &BwxProject) -> Vec<(Tick, u8)> {
        let track = &project.tracks[0];
        let unrolled = track.unrolled_for_playback();
        let mut notes: Vec<_> =
            unrolled.as_ref().unwrap_or(track).notes.iter().map(|n| (n.abs_tick, n.fret)).collect();
        notes.sort_unstable();
        notes
    }

    fn compacted(pattern: &str) -> (BwxProject, CompactStats) {
        let mut project = project_of(pattern);
        let before = playing(&project);
        let stats = project.compact_repeats();
        assert_eq!(playing(&project), before, "{pattern}: it plays differently");
        (project, stats)
    }

    #[test]
    fn identical_bars_roll_into_one_loop() {
        let (project, stats) = compacted("AAAAB");
        assert_eq!(stats, CompactStats { loops: 1, bars_removed: 3 });
        let track = &project.tracks[0];
        assert_eq!(track.bar_count, 2);
        assert_eq!(track.bar_mark_at(0).open_count(), 1);
        assert_eq!(track.bar_mark_at(0).closes(), [3]);
    }

    #[test]
    fn a_repeated_section_rolls_into_a_loop_of_several_bars() {
        let (project, stats) = compacted("ABCABCABCD");
        assert_eq!(stats, CompactStats { loops: 1, bars_removed: 6 });
        let track = &project.tracks[0];
        assert_eq!(track.bar_count, 4);
        assert_eq!(track.bar_mark_at(0).open_count(), 1);
        assert_eq!(track.bar_mark_at(2 * BAR).closes(), [2]);
    }

    #[test]
    fn a_repeat_inside_a_repeat_becomes_a_nested_loop() {
        let (project, stats) = compacted("AABAAB");
        assert_eq!(stats.loops, 2);
        let track = &project.tracks[0];
        assert_eq!(track.bar_count, 2);
        // Both loops open on the first bar; the inner one closes there.
        assert_eq!(track.bar_mark_at(0).open_count(), 2);
        assert_eq!(track.bar_mark_at(0).closes(), [1]);
        assert_eq!(track.bar_mark_at(BAR).closes(), [1]);
    }

    #[test]
    fn bars_that_differ_in_any_way_stay_separate() {
        let (project, stats) = compacted("ABAB");
        assert_eq!(stats.loops, 1);
        assert_eq!(project.tracks[0].bar_count, 2);
        let (project, stats) = compacted("ABCD");
        assert_eq!(stats, CompactStats::default());
        assert_eq!(project.tracks[0].bar_count, 4);
    }

    #[test]
    fn a_text_in_one_bar_keeps_it_apart() {
        let mut project = project_of("AAAA");
        let id = project.tracks[0].id;
        assert!(project.track_mut(id).unwrap().set_annotation(2 * BAR, "solo"));
        let before = playing(&project);
        let stats = project.compact_repeats();
        assert_eq!(playing(&project), before);
        // Bars 0-1 roll up; the bar with the text and the one after stay.
        assert_eq!(stats, CompactStats { loops: 1, bars_removed: 1 });
        let track = &project.tracks[0];
        assert_eq!(track.bar_count, 3);
        assert_eq!(track.annotations.len(), 1);
        assert_eq!(track.annotations[0].tick, BAR);
    }

    #[test]
    fn a_bend_in_one_bar_keeps_it_apart() {
        let mut project = project_of("AAA");
        let id = project.tracks[0].id;
        let note = project.tracks[0].notes.iter().find(|n| n.abs_tick == BAR).unwrap().id;
        let bend = crate::core::pitch::PitchEnvelope::bend(TICKS_PER_QUARTER, crate::core::pitch::FULL_BEND);
        assert!(project.track_mut(id).unwrap().set_bend(note, Some(bend)));
        let stats = project.compact_repeats();
        assert_eq!(stats, CompactStats::default());
        assert_eq!(project.tracks[0].bar_count, 3);
    }

    #[test]
    fn a_different_note_length_or_string_keeps_bars_apart() {
        let mut project = project_of("AA");
        let id = project.tracks[0].id;
        project.insert_note(id, BAR + TICKS_PER_QUARTER, TICKS_PER_QUARTER, 1, 3).unwrap();
        assert_eq!(project.compact_repeats(), CompactStats::default());
    }

    #[test]
    fn other_tracks_have_to_match_too() {
        let mut project = BwxProject::demo();
        project.tracks.truncate(2);
        for track in &mut project.tracks {
            track.notes.clear();
            track.bar_marks.clear();
            track.tuplets.clear();
            track.annotations.clear();
            track.tremolo_bar.clear();
            track.tempo_points.clear();
            track.volume_points.clear();
            track.pan_points.clear();
            track.time_signature_changes = vec![crate::core::project::TimeSignatureChange {
                at_tick: 0,
                signature: TimeSignature { numerator: 4, denominator: 4 },
            }];
            track.bar_count = 4;
        }
        let (a, b) = (project.tracks[0].id, project.tracks[1].id);
        for bar in 0..4 {
            project.insert_note(a, bar * BAR, TICKS_PER_QUARTER, 0, 1).unwrap();
            project.insert_note(b, bar * BAR, TICKS_PER_QUARTER, 0, if bar == 3 { 9 } else { 2 }).unwrap();
        }
        let stats = project.compact_repeats();
        // The second track differs in the last bar, so only 0-2 roll up.
        assert_eq!(stats, CompactStats { loops: 1, bars_removed: 2 });
        assert!(project.tracks.iter().all(|track| track.bar_count == 2));
        for track in &project.tracks {
            assert_eq!(track.bar_mark_at(0).closes(), [2]);
        }
    }

    #[test]
    fn bars_that_already_repeat_are_left_as_they_are() {
        let mut project = project_of("AAAAAA");
        project.tracks[0].set_repeat_open(2 * BAR, true);
        project.tracks[0].set_repeat_close(3 * BAR, 1);
        let before = playing(&project);
        let stats = project.compact_repeats();
        assert_eq!(playing(&project), before);
        // The marked bars 2-3 are fixed; bars 0-1 and 4-5 roll up separately.
        assert_eq!(stats, CompactStats { loops: 2, bars_removed: 2 });
        assert_eq!(project.tracks[0].bar_count, 4);
    }

    #[test]
    fn a_close_without_an_open_freezes_the_bars_before_it() {
        let mut project = project_of("AAAAAA");
        project.tracks[0].set_repeat_close(3 * BAR, 1);
        let before = playing(&project);
        project.compact_repeats();
        assert_eq!(playing(&project), before);
        // Bars 0-3 are frozen; 4 and 5 roll up.
        assert_eq!(project.tracks[0].bar_count, 5);
    }

    #[test]
    fn empty_bars_are_not_rolled_up() {
        let (project, stats) = compacted("....AB");
        assert_eq!(stats, CompactStats::default());
        assert_eq!(project.tracks[0].bar_count, 6);
    }

    #[test]
    fn a_note_that_runs_on_past_the_section_stops_it_looping() {
        let mut project = project_of("AAA");
        let id = project.tracks[0].id;
        // Stretch the last note of bar 0 over the barline into bar 1.
        let note = project.tracks[0].notes.iter().find(|n| n.abs_tick == 0).unwrap().id;
        project.track_mut(id).unwrap().notes.iter_mut().find(|n| n.id == note).unwrap().duration_ticks = BAR + 1;
        assert_eq!(project.compact_repeats(), CompactStats::default());
    }

    #[test]
    fn a_tie_into_the_section_stops_it_looping() {
        let mut project = project_of("AAA");
        let id = project.tracks[0].id;
        for note in &mut project.track_mut(id).unwrap().notes {
            note.duration_ticks = BAR;
        }
        for note in project.track_mut(id).unwrap().notes.iter_mut().filter(|n| n.abs_tick > 0) {
            note.tied_from_previous = Some(crate::core::project::TieOrigin::User);
        }
        assert_eq!(project.compact_repeats(), CompactStats::default());
    }

    #[test]
    fn a_long_run_is_split_when_it_passes_the_repeat_limit() {
        let count = usize::from(MAX_REPEAT_COUNT) + 5;
        let pattern = "A".repeat(count);
        let (project, stats) = compacted(&pattern);
        assert_eq!(stats.loops, 2);
        assert!(project.tracks[0].bar_count <= 3);
    }

    #[test]
    fn tempo_automation_after_the_removed_bars_moves_up() {
        let mut project = project_of("AAAB");
        project.tempo_points = vec![TempoPoint::new(0, 120.0), TempoPoint::new(3 * BAR, 90.0)];
        // The mark that opens the song does not set bar 0 apart.
        let stats = project.compact_repeats();
        assert_eq!(stats.bars_removed, 2);
        assert_eq!(project.tempo_points.last().unwrap().at_tick, BAR);
    }

    #[test]
    fn bars_inside_a_gradual_tempo_change_are_not_the_same() {
        let mut project = project_of("AAAB");
        let mut slowing = TempoPoint::new(0, 120.0);
        slowing.transition = TempoTransition::Progressive;
        project.tempo_points = vec![slowing, TempoPoint::new(3 * BAR, 60.0)];
        assert_eq!(project.compact_repeats().loops, 0);
    }

    #[test]
    fn a_different_tempo_inside_a_bar_keeps_it_apart() {
        let mut project = project_of("AAA");
        project.tempo_points = vec![TempoPoint::new(0, 120.0), TempoPoint::new(BAR + 480, 90.0)];
        assert_eq!(project.compact_repeats().loops, 0);
    }

    #[test]
    fn compacting_twice_changes_nothing_more() {
        let (mut project, _) = compacted("ABABAB");
        let before = project.clone();
        assert_eq!(project.compact_repeats(), CompactStats::default());
        assert_eq!(project, before);
    }
}
