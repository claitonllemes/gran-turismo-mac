use std::path::PathBuf;

use prep::events::{Event, Step};

#[test]
fn steps_are_numbered_in_order() {
    assert_eq!(Step::Disc.number(), 1);
    assert_eq!(Step::Build.number(), Step::ALL.len());
}

#[test]
fn events_are_one_json_line() {
    prep::i18n::set(prep::i18n::Lang::Pt);
    assert_eq!(
        Event::Step {
            step: Step::Explore
        }
        .to_json(),
        r#"{"event":"step","step":"explore","label":"exploração","index":5,"total":7}"#
    );
    assert_eq!(
        Event::Warning {
            message: "a \"b\"\n\tc\\d\u{1}".into()
        }
        .to_json(),
        r#"{"event":"warning","message":"a \"b\"\n\tc\\d\u0001"}"#
    );
    assert_eq!(
        Event::Compile {
            target: "gt4-run".into(),
            done: 3,
            total: 40
        }
        .to_json(),
        r#"{"event":"compile","target":"gt4-run","done":3,"total":40}"#
    );
    assert_eq!(
        Event::RoundEnd {
            round: 2,
            reason: "frame limit reached".into(),
            frames: None,
            added: 0,
            vu_programs: 51,
        }
        .to_json(),
        r#"{"event":"round_end","round":2,"reason":"frame limit reached","frames":null,"added":0,"vu_programs":51}"#
    );
    assert_eq!(
        Event::Done {
            runner: PathBuf::from("/a/gt4-run"),
            elf: PathBuf::from("/a/core.elf"),
            disc: PathBuf::from("/a/disc.iso"),
            memcard: PathBuf::from("/a/memcard.ps2"),
        }
        .to_json(),
        r#"{"event":"done","runner":"/a/gt4-run","elf":"/a/core.elf","disc":"/a/disc.iso","memcard":"/a/memcard.ps2"}"#
    );
}
