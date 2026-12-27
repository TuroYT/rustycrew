//! The colour that tells a project, or a member of the crew, from the others. The stylesheet
//! has the colours: see `[data-tone]` in `styles/tokens.css`.

use rustycrew_proto::ProjectId;

pub const TONES: usize = 6;

/// The same for a project on every device and whatever its place in the list.
pub fn of_project(id: &ProjectId) -> usize {
    // FNV-1a.
    let hash = id.as_str().bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    (hash ^ (hash >> 16)) as usize % TONES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tone_has_its_colours() {
        let tokens = include_str!("../styles/tokens.css");
        for tone in 0..TONES {
            let rule = format!("[data-tone=\"{tone}\"]");
            assert_eq!(tokens.matches(&rule).count(), 1, "{rule}");
        }
        assert!(!tokens.contains(&format!("[data-tone=\"{TONES}\"]")));
    }

    #[test]
    fn a_project_has_one_tone_and_all_are_used() {
        let tone = |n: usize| of_project(&format!("project-{n}").as_str().into());
        assert_eq!(tone(3), tone(3));
        assert!(of_project(&"".into()) < TONES);
        for wanted in 0..TONES {
            assert!((0..200).any(|n| tone(n) == wanted), "{wanted}");
        }
    }
}
