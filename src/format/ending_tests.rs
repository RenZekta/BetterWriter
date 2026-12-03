//! Alternate endings through the file formats.

use crate::core::BwxProject;

use super::{guitarpro, import_gp, import_musescore, midi, musescore, score, tuxguitar};

/// One track: bars 0 and 1 are a loop whose last bar is the first ending,
/// followed by one bar per further ending and a closing bar.
fn project_with_endings(endings: u8) -> BwxProject {
    let mut project = score::aligned_demo();
    project.tracks.truncate(1);
    let id = project.tracks[0].id;
    while project.tracks[0].bar_count < 4 {
        let last = project.tracks[0].bar_spans().last().unwrap().start;
        assert!(project.add_bar_after(id, last));
    }
    let spans = project.tracks[0].bar_spans();
    project.tracks[0].set_repeat_open(spans[0].start, true);
    project.tracks[0].set_repeat_close(spans[1].start, 1);
    project.add_alternate_ending(id, 1).unwrap();
    for _ in 2..endings {
        let bar = project.tracks[0]
            .ending_layout(1)
            .and_then(|layout| layout.later.last().map(|(_, bars)| bars.start))
            .unwrap();
        project.add_alternate_ending(id, bar).unwrap();
    }
    project
}

fn endings_of(project: &BwxProject) -> Vec<u8> {
    let track = &project.tracks[0];
    track.bar_spans().iter().map(|span| track.bar_mark_at(span.start).ending).collect()
}

fn order_of(project: &BwxProject) -> Vec<usize> {
    project.tracks[0].played_bars().iter().map(|played| played.bar).collect()
}

fn assert_endings_kept(original: &BwxProject, read: &BwxProject, what: &str) {
    assert_eq!(endings_of(read), endings_of(original), "{what}: the endings moved");
    assert_eq!(order_of(read), order_of(original), "{what}: the bars play in another order");
    let track = &read.tracks[0];
    assert_eq!(track.bar_mark_at(0).open_count(), 1, "{what}");
}

#[test]
fn the_test_project_plays_its_endings() {
    let project = project_with_endings(3);
    assert_eq!(endings_of(&project)[..5], [0, 1, 2, 3, 0]);
    // Loop 0-1 with bar 1 as the first ending; bars 2 and 3 are the others.
    assert_eq!(order_of(&project), [0, 1, 0, 2, 0, 3, 4, 5]);
}

#[test]
fn tuxguitar_keeps_alternate_endings() {
    for endings in [2, 3] {
        let project = project_with_endings(endings);
        let import = tuxguitar::import_tg(&tuxguitar::write_tg(&project).unwrap()).unwrap();
        assert_endings_kept(&project, &import.project, "tg");
        assert!(!import.report.iter().any(|line| line.contains("alternate")), "{:?}", import.report);
    }
}

#[test]
fn guitar_pro_keeps_alternate_endings() {
    for endings in [2, 3] {
        let project = project_with_endings(endings);
        let import = import_gp::import_gp(&guitarpro::write_gp(&project).unwrap()).unwrap();
        assert_endings_kept(&project, &import.project, "gp");
        assert!(!import.report.iter().any(|line| line.contains("alternate")), "{:?}", import.report);
    }
}

#[test]
fn guitar_pro_numbers_its_alternate_endings_in_the_master_bars() {
    let project = project_with_endings(2);
    let bytes = guitarpro::write_gp(&project).unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    std::io::Read::read_to_string(&mut archive.by_name("Content/score.gpif").unwrap(), &mut xml).unwrap();
    assert_eq!(xml.matches("<AlternateEndings>").count(), 2, "{xml}");
    assert!(xml.contains("<AlternateEndings>1</AlternateEndings>"));
    assert!(xml.contains("<AlternateEndings>2</AlternateEndings>"));
}

#[test]
fn musescore_keeps_alternate_endings() {
    for endings in [2, 3] {
        let project = project_with_endings(endings);
        let import = import_musescore::import_mscz(&musescore::write_mscz(&project).unwrap()).unwrap();
        assert_endings_kept(&project, &import.project, "mscz");
        assert!(!import.report.iter().any(|line| line.contains("spanners")), "{:?}", import.report);
    }
}

#[test]
fn musescore_writes_a_volta_over_each_ending() {
    let project = project_with_endings(2);
    let xml = String::from_utf8(musescore::write_mscx(&project).unwrap()).unwrap();
    assert_eq!(xml.matches("type=\"Volta\"").count(), 4, "a start and an end for each ending");
    assert!(xml.contains("<endings>1</endings>") && xml.contains("<endings>2</endings>"));
}

#[test]
fn a_midi_file_plays_the_endings_out() {
    let project = project_with_endings(2);
    let with = midi::write_midi(&project).unwrap();
    let mut plain = project.clone();
    plain.clear_alternate_endings(plain.tracks[0].id, 1, false);
    let without = midi::write_midi(&plain).unwrap();
    assert_ne!(with, without, "skipping the first ending on the second pass changes the file");
}
