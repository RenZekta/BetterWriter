//! Loops that cannot be written out are unrolled on export, and rolled up
//! again on import.

use crate::core::{BwxProject, TICKS_PER_QUARTER, Tick};

use super::{guitarpro, import_gp, import_musescore, musescore, score, tuxguitar};

const BAR: Tick = TICKS_PER_QUARTER * 4;

/// Bars A B C with a note each; A and B are opened as a loop twice over
/// (two loops from the same bar), played four times.
fn stacked_project() -> BwxProject {
    let mut project = score::aligned_demo();
    project.tracks.truncate(1);
    let track = &mut project.tracks[0];
    track.notes.clear();
    track.bar_marks.clear();
    track.tuplets.clear();
    track.annotations.clear();
    track.tremolo_bar.clear();
    track.bar_count = 3;
    let id = track.id;
    for (bar, fret) in [(0, 1), (1, 2), (2, 3)] {
        project.insert_note(id, bar * BAR, TICKS_PER_QUARTER, 0, fret).unwrap();
    }
    let track = &mut project.tracks[0];
    track.set_open_count(0, 2);
    track.set_closes(BAR, &[1, 1]);
    project
}

fn frets_played(project: &BwxProject) -> Vec<u8> {
    let track = &project.tracks[0];
    let unrolled = track.unrolled_for_playback();
    let mut notes: Vec<_> = unrolled.as_ref().unwrap_or(track).notes.iter().map(|n| (n.abs_tick, n.fret)).collect();
    notes.sort_unstable();
    notes.into_iter().map(|(_, fret)| fret).collect()
}

#[test]
fn the_stacked_project_plays_four_passes() {
    assert_eq!(frets_played(&stacked_project()), [1, 2, 1, 2, 1, 2, 1, 2, 3]);
}

fn assert_unrolled_then_rolled(read: &BwxProject, what: &str) {
    let track = &read.tracks[0];
    assert_eq!(track.bar_count, 9, "{what}: the bars are written out");
    assert!(!track.has_repeats(), "{what}: no loop is left in the file");
    assert_eq!(frets_played(read), [1, 2, 1, 2, 1, 2, 1, 2, 3], "{what}: it plays the same");
    let mut rolled = read.clone();
    let stats = rolled.compact_repeats();
    assert_eq!(stats.bars_removed, 6, "{what}");
    assert_eq!(rolled.tracks[0].bar_count, 3, "{what}");
    assert_eq!(rolled.tracks[0].bar_mark_at(0).open_count(), 1, "{what}");
    assert_eq!(rolled.tracks[0].bar_mark_at(BAR).closes(), [3], "{what}");
    assert_eq!(frets_played(&rolled), [1, 2, 1, 2, 1, 2, 1, 2, 3], "{what}: rolled up, it plays the same");
}

#[test]
fn tuxguitar_gets_the_loops_written_out_and_can_roll_them_up() {
    let import = tuxguitar::import_tg(&tuxguitar::write_tg(&stacked_project()).unwrap()).unwrap();
    assert_unrolled_then_rolled(&import.project, "tg");
}

#[test]
fn guitar_pro_gets_the_loops_written_out_and_can_roll_them_up() {
    let import = import_gp::import_gp(&guitarpro::write_gp(&stacked_project()).unwrap()).unwrap();
    assert_unrolled_then_rolled(&import.project, "gp");
}

#[test]
fn musescore_gets_the_loops_written_out_and_can_roll_them_up() {
    let import = import_musescore::import_mscz(&musescore::write_mscz(&stacked_project()).unwrap()).unwrap();
    assert_unrolled_then_rolled(&import.project, "mscz");
}

#[test]
fn loops_that_a_format_can_hold_are_still_written_as_loops() {
    let mut project = stacked_project();
    project.tracks[0].set_open_count(0, 1);
    project.tracks[0].set_closes(BAR, &[1]);
    let import = import_gp::import_gp(&guitarpro::write_gp(&project).unwrap()).unwrap();
    assert_eq!(import.project.tracks[0].bar_count, 3);
    assert_eq!(import.project.tracks[0].bar_mark_at(0).open_count(), 1);
    assert_eq!(import.project.tracks[0].bar_mark_at(BAR).closes(), [1]);
}

#[test]
fn tracks_that_repeat_differently_export_with_their_loops_written_out() {
    let mut project = stacked_project();
    project.tracks[0].set_open_count(0, 1);
    project.tracks[0].set_closes(BAR, &[1]);
    let mut second = project.tracks[0].clone();
    second.id += 1;
    second.bar_marks.clear();
    project.tracks.push(second);
    assert!(project.has_diverging_repeats());
    for (what, read) in [
        ("tg", tuxguitar::import_tg(&tuxguitar::write_tg(&project).unwrap()).unwrap().project),
        ("gp", import_gp::import_gp(&guitarpro::write_gp(&project).unwrap()).unwrap().project),
        ("mscz", import_musescore::import_mscz(&musescore::write_mscz(&project).unwrap()).unwrap().project),
    ] {
        assert_eq!(read.tracks.len(), 2, "{what}");
        // The first track plays bars A B A B C; the second A B C and rests.
        assert!(read.tracks.iter().all(|track| track.bar_count == 5 && !track.has_repeats()), "{what}");
        let frets = |index: usize| {
            let mut notes: Vec<_> = read.tracks[index].notes.iter().map(|n| (n.abs_tick, n.fret)).collect();
            notes.sort_unstable();
            notes.into_iter().map(|(_, fret)| fret).collect::<Vec<_>>()
        };
        assert_eq!(frets(0), [1, 2, 1, 2, 3], "{what}");
        assert_eq!(frets(1), [1, 2, 3], "{what}");
    }
}

/// Two tracks of three bars; the first loops bars A and B, the second does
/// not loop at all.
fn diverging_project() -> BwxProject {
    let mut project = score::aligned_demo();
    project.tracks.truncate(2);
    for track in &mut project.tracks {
        track.notes.clear();
        track.bar_marks.clear();
        track.tuplets.clear();
        track.annotations.clear();
        track.tremolo_bar.clear();
        track.bar_count = 3;
    }
    for index in 0..2 {
        let id = project.tracks[index].id;
        for (bar, fret) in [(0, 1), (1, 2), (2, 3)] {
            project.insert_note(id, bar * BAR, TICKS_PER_QUARTER, 0, fret).unwrap();
        }
    }
    project.tracks[0].set_repeat_open(0, true);
    project.tracks[0].set_repeat_close(BAR, 1);
    project
}

fn assert_diverging_unrolled(read: &BwxProject, what: &str) {
    assert_eq!(read.tracks.len(), 2, "{what}");
    assert!(read.tracks.iter().all(|track| track.bar_count == 5 && !track.has_repeats()), "{what}");
    let frets = |index: usize| {
        let mut notes: Vec<_> = read.tracks[index].notes.iter().map(|n| (n.abs_tick, n.fret)).collect();
        notes.sort_unstable();
        notes.into_iter().map(|(_, fret)| fret).collect::<Vec<_>>()
    };
    assert_eq!(frets(0), [1, 2, 1, 2, 3], "{what}: the looping track is written out");
    assert_eq!(frets(1), [1, 2, 3], "{what}: the other one plays once and rests");
}

#[test]
fn tracks_with_different_loops_export_to_every_score_format() {
    let project = diverging_project();
    assert!(crate::core::validation::CompatibilityReport::analyze(&project, BAR * 8).standard_exports_enabled);
    let tg = tuxguitar::import_tg(&tuxguitar::write_tg(&project).unwrap()).unwrap();
    assert_diverging_unrolled(&tg.project, "tg");
    let gp = import_gp::import_gp(&guitarpro::write_gp(&project).unwrap()).unwrap();
    assert_diverging_unrolled(&gp.project, "gp");
    let mscz = import_musescore::import_mscz(&musescore::write_mscz(&project).unwrap()).unwrap();
    assert_diverging_unrolled(&mscz.project, "mscz");
}
