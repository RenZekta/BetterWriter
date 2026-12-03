use std::path::Path;

use thiserror::Error;

use crate::core::BwxProject;

mod extras;
pub mod guitarpro;
pub mod import;
mod import_gp;
mod import_midi;
mod import_musescore;
pub mod midi;
pub mod musescore;
#[cfg(test)]
mod ending_tests;
#[cfg(test)]
mod pitch_tests;
#[cfg(test)]
mod repeat_tests;
pub mod score;
pub mod tuxguitar;
pub mod xml;

#[derive(Debug, Error)]
pub enum FormatError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("MessagePack serialization failed: {0}")]
    MessagePackEncode(#[from] rmp_serde::encode::Error),
    #[error("MessagePack deserialization failed: {0}")]
    MessagePackDecode(#[from] rmp_serde::decode::Error),
    #[error("zip archive failed: {0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("standard export is disabled: {0}")]
    Incompatible(String),
    #[error("unsupported format: {0}")]
    UnsupportedFormat(String),
}

/// Every zstd frame starts with this number; MessagePack never does, so it
/// tells a compressed .bwx from an older, uncompressed one.
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
/// Compression level of a saved .bwx: the field names repeat all over a
/// project, so a high level pays off, and saving is rare.
const BWX_ZSTD_LEVEL: i32 = 19;

/// The project as MessagePack with field names, compressed with zstd.
pub fn encode_bwx(project: &BwxProject) -> Result<Vec<u8>, FormatError> {
    let payload = rmp_serde::to_vec_named(project)?;
    Ok(zstd::bulk::compress(&payload, BWX_ZSTD_LEVEL)?)
}

/// Reads a .bwx, compressed or the older uncompressed kind.
pub fn decode_bwx(bytes: &[u8]) -> Result<BwxProject, FormatError> {
    let mut project: BwxProject = if bytes.starts_with(&ZSTD_MAGIC) {
        rmp_serde::from_slice(&zstd::stream::decode_all(bytes)?)?
    } else {
        rmp_serde::from_slice(bytes)?
    };
    project.ensure_slot_ids();
    Ok(project)
}

pub fn save_bwx(path: impl AsRef<Path>, project: &BwxProject) -> Result<(), FormatError> {
    std::fs::write(path, encode_bwx(project)?)?;
    Ok(())
}

/// Opens a project of any format the program reads, with the list of what
/// the file held that the project has no place for yet.
pub fn open_project(path: impl AsRef<Path>) -> Result<import::Import, FormatError> {
    let path = path.as_ref();
    let bytes = std::fs::read(path)?;
    let own = |project| import::Import {
        project,
        report: Vec::new(),
    };
    match extension(path).as_deref() {
        Some("bwx") => decode_bwx(&bytes).map(own),
        Some("tg") => tuxguitar::import_tg(&bytes),
        Some("gp") => import_gp::import_gp(&bytes),
        Some("mid" | "midi") => import_midi::import_midi(&bytes),
        Some("mscz") => import_musescore::import_mscz(&bytes),
        Some("mscx") => import_musescore::import_mscx(&bytes),
        Some(other) => Err(FormatError::UnsupportedFormat(format!(
            ".{other} loading is not implemented"
        ))),
        None => Err(FormatError::UnsupportedFormat(
            "file has no extension".to_owned(),
        )),
    }
}

pub fn save_project(path: impl AsRef<Path>, project: &BwxProject) -> Result<(), FormatError> {
    let path = path.as_ref();
    match extension(path).as_deref() {
        Some("bwx") => save_bwx(path, project),
        Some("tg" | "gp" | "mscz" | "mscx") => export_project(path, project),
        Some(other) => Err(FormatError::UnsupportedFormat(format!(
            ".{other} saving is not implemented yet"
        ))),
        None => save_bwx(path.with_extension("bwx"), project),
    }
}

/// Writes `project` in the standard format its extension names: `.tg`, `.gp`,
/// `.mid` or `.mscz` / `.mscx`.
pub fn export_project(path: impl AsRef<Path>, project: &BwxProject) -> Result<(), FormatError> {
    let path = path.as_ref();
    let bytes = match extension(path).as_deref() {
        Some("tg") => tuxguitar::write_tg(project)?,
        Some("gp") => guitarpro::write_gp(project)?,
        Some("mid" | "midi") => midi::write_midi(project)?,
        Some("mscz") => musescore::write_mscz(project)?,
        Some("mscx") => musescore::write_mscx(project)?,
        Some(other) => {
            return Err(FormatError::UnsupportedFormat(format!(
                ".{other} export is not implemented"
            )));
        }
        None => {
            return Err(FormatError::UnsupportedFormat(
                "file has no extension".to_owned(),
            ));
        }
    };
    std::fs::write(path, bytes)?;
    Ok(())
}

fn extension(path: &Path) -> Option<String> {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_exported_format_opens_again_by_its_extension() {
        let dir = std::env::temp_dir().join(format!("bw_import_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = score::aligned_demo();
        for name in ["a.tg", "a.gp", "a.mid", "a.mscz", "a.mscx"] {
            let path = dir.join(name);
            export_project(&path, &project).unwrap();
            let import = open_project(&path).unwrap_or_else(|err| panic!("{name}: {err}"));
            assert_eq!(import.project.tracks.len(), project.tracks.len(), "{name}");
            assert!(import.project.tracks[0].notes.len() > 1, "{name}");
        }
        std::fs::write(dir.join("a.xyz"), b"x").unwrap();
        assert!(open_project(dir.join("a.xyz")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn texts_above_the_score_survive_the_notation_formats() {
        let dir = std::env::temp_dir().join(format!("bw_texts_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut project = score::aligned_demo();
        let starts: Vec<_> = project.tracks[0].notes.iter().map(|note| note.abs_tick).collect();
        project.tracks[0].set_annotation(starts[0], "Intro & <riff>");
        project.tracks[0].set_annotation(starts[2], "let ring");
        let expected: Vec<_> = project.tracks[0].annotations.clone();
        for name in ["t.tg", "t.gp", "t.mscz", "t.mscx"] {
            let path = dir.join(name);
            export_project(&path, &project).unwrap();
            let import = open_project(&path).unwrap_or_else(|err| panic!("{name}: {err}"));
            assert_eq!(import.project.tracks[0].annotations, expected, "{name}");
            assert!(
                !import.report.iter().any(|line| line.contains("text")),
                "{name}: {:?}",
                import.report
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_picks_the_format_from_the_extension() {
        let dir = std::env::temp_dir().join(format!("bw_export_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = score::aligned_demo();
        for (name, magic) in [
            ("a.tg", &b"\x00"[..]),
            ("a.gp", &b"PK"[..]),
            ("a.mid", &b"MThd"[..]),
            ("a.mscz", &b"PK"[..]),
            ("a.mscx", &b"<?xml"[..]),
        ] {
            let path = dir.join(name);
            export_project(&path, &project).unwrap();
            let bytes = std::fs::read(&path).unwrap();
            assert!(bytes.windows(magic.len()).any(|w| w == magic) || name == "a.tg", "{name}");
            assert!(!bytes.is_empty(), "{name}");
        }
        assert!(matches!(
            export_project(dir.join("a.pdf"), &project),
            Err(FormatError::UnsupportedFormat(_))
        ));
        assert!(matches!(
            export_project(dir.join("a.gp"), &BwxProject::demo()),
            Err(FormatError::Incompatible(_))
        ));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn bwx_round_trip_preserves_tracks() {
        let project = BwxProject::demo();
        let bytes = encode_bwx(&project).unwrap();
        let decoded = decode_bwx(&bytes).unwrap();
        assert_eq!(decoded.tracks.len(), 2);
        assert_eq!(decoded.tracks[0].notes[0].fret, 0);
    }

    #[test]
    fn bwx_round_trip_keeps_repeat_signs_and_the_sound_chain() {
        let mut project = BwxProject::demo();
        let bar = project.tracks[0].bar_spans()[1].start;
        project.tracks[0].set_repeat_open(bar, true);
        project.tracks[0].set_repeat_close(bar, 2);
        let slot = |name: &str, instrument: bool| crate::core::SoundChainSlot {
            id: crate::core::fresh_slot_id(),
            name: name.to_owned(),
            path: format!("/x/{name}.vst3"),
            is_instrument: instrument,
            vendor: "Acme".to_owned(),
            state: vec![1, 2, 3],
            ..Default::default()
        };
        project.tracks[0].sound_chain.push(slot("Amp", false));
        project.tracks[0].sound_chain.push(slot("Piano", true));
        project.tracks[0].sound_chain[0].bypassed = true;
        project.master_chain.push(slot("Verb", false));
        project.master_fx_bypassed = true;
        project.tracks[0].fx_bypassed = true;
        let decoded = decode_bwx(&encode_bwx(&project).unwrap()).unwrap();
        assert_eq!(decoded, project);
        assert!(decoded.tracks[0].fx_bypassed && decoded.master_fx_bypassed);
        assert_eq!(decoded.master_chain.len(), 1);
        assert_ne!(
            decoded.tracks[0].sound_chain[0].id,
            decoded.tracks[0].sound_chain[1].id
        );
        assert_eq!(decoded.tracks[0].bar_mark_at(bar).repeat_close, 2);
    }

    #[test]
    fn bwx_round_trip_keeps_stacked_loops_and_endings() {
        let mut project = BwxProject::demo();
        let spans = project.tracks[0].bar_spans();
        project.tracks[0].set_open_count(spans[0].start, 2);
        project.tracks[0].set_closes(spans[1].start, &[1, 3]);
        let id = project.tracks[0].id;
        project.add_alternate_ending(id, 1).unwrap();
        let decoded = decode_bwx(&encode_bwx(&project).unwrap()).unwrap();
        assert_eq!(decoded, project);
        let first = decoded.tracks[0].bar_mark_at(spans[0].start);
        assert_eq!(first.open_count(), 2);
        assert_eq!(decoded.tracks[0].bar_mark_at(spans[1].start).closes(), [1, 3]);
        assert_eq!(decoded.tracks[0].bar_mark_at(spans[1].start).ending, 1);
    }

    #[test]
    fn a_saved_bwx_is_compressed_and_older_uncompressed_files_still_open() {
        let project = BwxProject::demo();
        let raw = rmp_serde::to_vec_named(&project).unwrap();
        let packed = encode_bwx(&project).unwrap();
        assert!(packed.starts_with(&ZSTD_MAGIC));
        assert!(packed.len() * 3 < raw.len(), "{} bytes packed, {} raw", packed.len(), raw.len());
        assert_eq!(decode_bwx(&packed).unwrap(), project);
        assert_eq!(decode_bwx(&raw).unwrap(), project);
    }

    #[test]
    fn garbage_after_the_zstd_magic_is_an_error_not_a_panic() {
        let mut bytes = ZSTD_MAGIC.to_vec();
        bytes.extend_from_slice(&[1, 2, 3, 4, 5]);
        assert!(decode_bwx(&bytes).is_err());
    }

    #[test]
    fn a_bar_mark_from_an_older_file_loads_without_stacking() {
        #[derive(serde::Serialize)]
        struct OldMark {
            at_tick: i64,
            repeat_open: bool,
            repeat_close: u16,
        }
        let bytes = rmp_serde::to_vec_named(&OldMark { at_tick: 960, repeat_open: true, repeat_close: 2 }).unwrap();
        let mark: crate::core::project::BarMark = rmp_serde::from_slice(&bytes).unwrap();
        assert_eq!((mark.open_count(), mark.closes(), mark.ending), (1, vec![2], 0));
    }
}

#[cfg(test)]
mod slot_id_tests {
    use super::*;
    use crate::core::SoundChainSlot;

    #[test]
    fn slots_saved_without_ids_get_distinct_ones_on_load() {
        let mut project = BwxProject::demo();
        for chain in [&mut project.tracks[0].sound_chain, &mut project.master_chain] {
            chain.push(SoundChainSlot::default());
            chain.push(SoundChainSlot::default());
        }
        let decoded = decode_bwx(&encode_bwx(&project).unwrap()).unwrap();
        let mut ids: Vec<u64> = decoded.tracks[0]
            .sound_chain
            .iter()
            .chain(&decoded.master_chain)
            .map(|slot| slot.id)
            .collect();
        assert!(ids.iter().all(|id| *id != 0));
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 4);
    }
}
