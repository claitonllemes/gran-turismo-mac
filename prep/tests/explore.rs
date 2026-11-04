use prep::explore::{
    Outcome, append_text, card_has_save, default_presses, new_entries, ninja_progress, outcome,
    parse_addresses,
};

#[test]
fn default_script_presses_start_then_cross_every_300_frames() {
    assert_eq!(
        default_presses(1500),
        ["300:start", "600:cross", "900:cross", "1200:cross"]
    );
    assert_eq!(default_presses(300), ["300:start"]);
}

#[test]
fn addresses_are_hex_words_with_comments() {
    let text = "1000 0x2000\n# tudo comentado 3000\n  4abc # depois 5000\nzz\n";
    assert_eq!(
        parse_addresses(text).into_iter().collect::<Vec<_>>(),
        [0x1000, 0x2000, 0x4abc]
    );
}

#[test]
fn new_entries_skip_known_and_repeated_misses() {
    let entries = "1000\n2000\n";
    let misses = "3000\n1000\n3000\n0x2800\n";
    assert_eq!(new_entries(entries, misses), [0x2800, 0x3000]);
    assert!(new_entries(entries, "").is_empty());
}

#[test]
fn appended_entries_start_on_a_new_line() {
    assert_eq!(append_text("", &[0x10, 0xabc]), "10\nabc\n");
    assert_eq!(append_text("1000", &[0x10]), "\n10\n");
    assert_eq!(append_text("1000\n", &[0x10]), "10\n");
    assert_eq!(append_text("1000", &[]), "\n");
}

#[test]
fn outcome_reads_the_halt_reason_and_frame_count() {
    let log = "[mc] card in slot 1: x\n[ee] halted: missing code at 0x00123450 (ra 0x00100000)\n\
               [ee] stopped after 1882 frames, 9254673082 cycles: missing code at 0x00123450 (ra 0x00100000)\n";
    assert_eq!(
        outcome(log),
        Outcome {
            reason: Some("missing code at 0x00123450 (ra 0x00100000)".into()),
            frames: Some(1882),
        }
    );
    let limit = "[ee] stopped after 3600 frames, 17697253269 cycles: frame limit reached\n";
    assert_eq!(
        outcome(limit).reason.as_deref(),
        Some("frame limit reached")
    );
    assert_eq!(outcome(limit).frames, Some(3600));
    assert_eq!(outcome("segfault\n"), Outcome::default());
}

#[test]
fn ninja_status_lines() {
    assert_eq!(
        ninja_progress("[12/345] Building CXX object x.o"),
        Some((12, 345))
    );
    assert_eq!(ninja_progress("ninja: no work to do."), None);
    assert_eq!(ninja_progress("[a/b] x"), None);
}

#[test]
fn save_is_found_by_the_disc_serial() {
    let mut card = vec![0u8; 4096];
    card[1000..1020].copy_from_slice(b"BASCUS-97328GAMEDATA");
    assert!(card_has_save(&card, "SCUS-97328"));
    assert!(!card_has_save(&card, "SCES-51719"));
    assert!(!card_has_save(&card, ""));
}
