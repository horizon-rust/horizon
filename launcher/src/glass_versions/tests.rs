use super::*;

#[test]
fn nightly_cards_are_headed_by_their_commit() {
    let release = Release {
        tag: "nightly-2026-11-07-4aa6854".into(),
        name: "Nightly 2026-11-07 · 4aa6854".into(),
        body: String::new(),
        date: "2026-11-07".into(),
        time: "14:32".into(),
        asset: None,
        withdrawn: false,
        prerelease: true,
        nightly: Some("nightly".into()),
        minecraft: None,
    };

    let (title, line) = nightly_card_text(&release).expect("nightlies have card text");
    assert_eq!(title, "4aa6854");
    assert_eq!(line, "Nov 7, 14:32 UTC");
}
